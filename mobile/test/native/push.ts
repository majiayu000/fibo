// Isolated process. Never import a real SDK module, make an HTTP request or read a device.
import { expect, mock, test } from 'bun:test';
import type { DevicePushToken, Notification, NotificationHandler, NotificationResponse } from 'expo-notifications';
import { setLanguage } from '../../src/i18n';

const platform = { OS: 'android' };
const extra = { eas: { projectId: '' }, fiboPushAndroid: false };
let go = false;
let installed = false;
const environment: unknown[] = [];
const actions: unknown[] = [];
let onPress: (() => void) | undefined;
mock.module('expo', () => ({
  isRunningInExpoGo: () => { environment.push(['go']); return go; },
  requireOptionalNativeModule: (name: string) => { environment.push(['module', name]); return installed ? {} : null; },
}));
mock.module('expo-constants', () => ({ default: { expoConfig: { extra } } }));
mock.module('react-native', () => ({
  Platform: platform,
  Alert: {
    alert(title: string, detail: string, buttons: { text: string; style?: string; onPress: () => void }[]) {
      actions.push(['alert', title, detail, buttons.map(({ text, style }) => ({ text, style }))]);
      onPress = buttons[1].onPress;
    },
  },
}));
mock.module('../../src/remote/hub', () => ({
  write: async (...args: unknown[]) => { actions.push(['write', ...args]); },
  refresh: async (...args: unknown[]) => { actions.push(['refresh', ...args]); },
  supports: () => false, remote: () => null, getMachine: () => null, NOT_YET: '',
}));
mock.module('../../src/store/settings', () => ({
  readSettings: async () => { actions.push(['readSettings']); return { confirmDanger: true }; },
}));
mock.module('expo-notifications', () => ({}));
const { nativePush, NativePush } = await import('../../src/push/native');
const { approveNotification, deny } = await import('../../src/actions');
setLanguage('zh');

const projectId = '00000000-0000-4000-8000-000000000001';
const token = 'ExponentPushToken[unit_test_only]';
const data = { fibo: 1, notice: '01'.repeat(16), proof: '22'.repeat(32) };
const notification = { request: { content: { data, categoryIdentifier: 'fiboApproval' } } } as unknown as Notification;
const response: NotificationResponse = { actionIdentifier: 'fiboAllowOnce', notification };
const channel = ['channel', 'fibo', { name: 'Fibo', importance: 6, lockscreenVisibility: 2 }];
const category = ['category', 'fiboApproval', [{
  identifier: 'fiboAllowOnce', buttonTitle: '允许一次', options: { opensAppToForeground: true, isAuthenticationRequired: true },
}]];
function fixture(ios = false) {
  const calls: unknown[] = [];
  const state = {
    granted: true, canAskAgain: true, accept: true, failure: false, token, importance: 6,
    listen: (_response: NotificationResponse) => {},
    device: (_device: DevicePushToken) => {},
    handler: null as NotificationHandler | null,
  };
  const sdk = {
    AndroidImportance: { HIGH: 6, NONE: 2 },
    AndroidNotificationVisibility: { PRIVATE: 2 },
    DEFAULT_ACTION_IDENTIFIER: 'default',
    async setNotificationChannelAsync(...args: unknown[]) {
      calls.push(['channel', ...args]);
      return { importance: state.importance };
    },
    async getPermissionsAsync(...args: unknown[]) {
      calls.push(['check', ...args]);
      return { granted: state.granted, canAskAgain: state.canAskAgain };
    },
    async requestPermissionsAsync(...args: unknown[]) {
      calls.push(['request', ...args]);
      return { granted: state.accept };
    },
    async setNotificationCategoryAsync(...args: unknown[]) { calls.push(['category', ...args]); },
    async getExpoPushTokenAsync(...args: unknown[]) {
      calls.push(['token', ...args]);
      if (state.failure) throw new Error('SDK error containing ' + token);
      return { type: 'expo', data: state.token };
    },
    setNotificationHandler(handler: NotificationHandler | null) {
      calls.push(['handler', handler === null ? null : Object.keys(handler)]);
      state.handler = handler;
    },
    addNotificationResponseReceivedListener(cb: (response: NotificationResponse) => void) {
      state.listen = cb;
      calls.push(['observe', 'response']);
      return { remove: () => { calls.push(['remove', 'response']); } };
    },
    addPushTokenListener(cb: (device: DevicePushToken) => void) {
      state.device = cb;
      calls.push(['observe', 'device']);
      return { remove: () => { calls.push(['remove', 'device']); } };
    },
    getLastNotificationResponse(...args: unknown[]) { calls.push(['initial', ...args]); return response; },
    clearLastNotificationResponse(...args: unknown[]) { calls.push(['clear', ...args]); },
  };
  return { calls, state, client: new NativePush(sdk as unknown as typeof import('expo-notifications'), projectId, ios ? 'ios' : 'android') };
}

test('web, missing build metadata, Expo Go and a missing module never load the adapter', () => {
  // Skipping the project or FCM check would probe a module before it is safe to do so.
  const results = [nativePush()];
  extra.eas.projectId = projectId;
  results.push(nativePush());
  extra.fiboPushAndroid = true;
  platform.OS = 'web';
  results.push(nativePush());
  platform.OS = 'android';
  go = true;
  results.push(nativePush());
  go = false;
  results.push(nativePush());
  installed = true;
  expect({ results, environment }).toEqual({
    results: [null, null, null, null, null],
    environment: [['go'], ['go'], ['module', 'ExpoPushTokenManager']],
  });
});

test('Android checks the channel before permissions and only an explicit opt-in can prompt', async () => {
  const { client, state, calls } = fixture();
  state.granted = false;
  state.accept = false;
  const automatic = await client.obtain();
  const requested = await client.permission(true);
  state.canAskAgain = false;
  const permanentlyDenied = await client.permission(true);
  state.importance = 2;
  const blocked = await client.obtain();
  // A passive permission request, or a channel created after a token read, changes this trace.
  expect({ automatic, requested, permanentlyDenied, blocked, calls }).toEqual({
    automatic: 'permission', requested: 'permission', permanentlyDenied: 'permission', blocked: 'permission',
    calls: [channel, ['check'], channel, ['check'], ['request'], channel, ['check'], channel],
  });
});

test('category requests foreground review and concurrent registrations share one acquisition', async () => {
  const { client, calls } = fixture();
  // A background action, second token request or non-project-scoped token changes exact SDK calls.
  expect({ tokens: await Promise.all([client.obtain(), client.obtain()]), calls }).toEqual({
    tokens: [{ token, project: projectId }, { token, project: projectId }], calls: [channel, ['check'], category, ['token', { projectId }]],
  });
});

test('SDK failures and malformed responses never leak error text or become usable tokens', async () => {
  const { client, state, calls } = fixture(true);
  state.failure = true;
  const failed = await client.obtain();
  state.failure = false;
  state.token = 'not a token';
  const invalid = await client.obtain();
  // Returning e.message or failing to validate the SDK response breaks the public contract.
  expect({ failed, invalid, calls }).toEqual({
    failed: 'token', invalid: 'token',
    calls: [['check'], category, ['token', { projectId }], ['check'], category, ['token', { projectId }]],
  });
});

test('one cold/live interaction is consumed once, foreground data is checked, token rotation never recurses', async () => {
  const { client, state, calls } = fixture(true);
  const close = client.observe(
    value => { calls.push(['accept', value]); return true; },
    value => { calls.push(['received', value]); },
    () => { calls.push(['renew']); },
  );
  state.listen(response);
  const device: DevicePushToken = { type: 'ios', data: 'simulated_device' };
  state.device(device);
  state.device(device);
  const valid = await state.handler?.handleNotification(notification);
  const bogus = await state.handler?.handleNotification({ request: { content: { data: { url: 'bad' } } } } as unknown as Notification);
  const rotated = await client.obtain();
  close?.();
  // No replay gate means a second receive. No native token means the SDK recursively fetches another.
  const tap = { notice: data.notice, proof: data.proof, action: 'allow_once' };
  expect({ valid, bogus, rotated, calls }).toEqual({
    valid: { shouldShowBanner: true, shouldShowList: true, shouldPlaySound: true, shouldSetBadge: false },
    bogus: { shouldShowBanner: false, shouldShowList: false, shouldPlaySound: false, shouldSetBadge: false },
    rotated: { token, project: projectId },
    calls: [
      ['handler', ['handleNotification']], ['observe', 'response'], ['observe', 'device'], ['initial'],
      ['accept', tap], ['received', tap], ['clear'], ['clear'], ['renew'], ['accept', { ...tap, action: 'open' }],
      ['check'], category, ['token', { projectId, devicePushToken: device }],
      ['remove', 'response'], ['remove', 'device'], ['handler', null],
    ],
  });
});

test('notification review shares the ordinary approval lock and cannot bypass danger confirmation', async () => {
  const card = { id: 'pty', session: 's', approval: 'question', space: 'a', tab: '', cwd: '', phase: 'waiting' as const };
  const ask = { subject: 'git push example', kind: 'fixture', known: true, truncated: false, note: '', detail: '', always: '' };
  const answer = approveNotification('mac', 'pty', ask, async () => { actions.push(['once']); });
  await Promise.resolve();
  const denied = await deny('mac', card, ask);
  const before = [...actions];
  onPress?.();
  const result = await answer;
  await Bun.sleep(350);
  // A separate lock or fallback to the standard answer RPC adds a write and skips the guarded callback.
  const alert = ['alert', '确定允许？', 'git push example', [
    { text: '取消', style: 'cancel' }, { text: '允许', style: 'default' },
  ]];
  expect({ before, denied, result, actions }).toEqual({
    before: [['readSettings'], alert], denied: false, result: true,
    actions: [['readSettings'], alert, ['once'], ['refresh', 'mac']],
  });
});
