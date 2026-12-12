// Isolated process. Never import a real SDK module, make an HTTP request or read a device.
import { expect, mock, test } from 'bun:test';
import { createHmac } from 'node:crypto';
import type { DevicePushToken, Notification, NotificationHandler, NotificationResponse } from 'expo-notifications';
import { setLanguage } from '../../src/i18n';
import { registrationPolicy } from '../../src/push/policy';
import type { Settings } from '../../src/store/settings';
import { sync } from '../../src/push/registration';
import type { Machine } from '../../src/remote/types';

const platform = { OS: 'android' };
const extra = { eas: { projectId: '' }, fiboPushAndroid: false };
let go = false;
let installed = false;
const environment: unknown[] = [];
const actions: unknown[] = [];
let onPress: (() => void) | undefined;
const lifecycle: unknown[] = [];
let onFocus: (state: string) => Promise<void> = async () => { throw new Error('missing AppState listener'); };
mock.module('expo', () => ({
  isRunningInExpoGo: () => { environment.push(['go']); return go; },
  requireOptionalNativeModule: (name: string) => { environment.push(['module', name]); return installed ? {} : null; },
}));
mock.module('expo-constants', () => ({ default: { expoConfig: { extra } } }));
mock.module('react-native', () => ({
  Platform: platform,
  AppState: {
    addEventListener(name: string, callback: typeof onFocus) {
      lifecycle.push(['watch',name]);
      onFocus = callback;
      return { remove() { lifecycle.push(['unwatch']); } };
    },
  },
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
mock.module('expo-notifications', () => ({
  AndroidImportance: { HIGH: 6, NONE: 2 },
  AndroidNotificationVisibility: { PRIVATE: 2 },
  async setNotificationChannelAsync(...args: unknown[]) { environment.push(['channel', ...args]); return { importance: 6 }; },
  async getPermissionsAsync(...args: unknown[]) { environment.push(['check', ...args]); return { granted: true }; },
}));
const { nativePush, NativePush, attachNative } = await import('../../src/push/native');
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
function policyStore(initial?: Settings) {
  const warnings: string[] = [];
  const writes: Settings[] = [];
  let value = initial ?? {
    appearance: 'system', language: 'zh', confirmDanger: true, push: { a: true, b: true },
    notify: { approval: true, waiting: true, error: true, done: false, quiet: false },
  };
  const policy = registrationPolicy({
    get: () => value,
    async set(update) {
      const next = update(value);
      if (next !== value) writes.push(next);
      value = next;
    },
  }, warning => warnings.push(warning));
  return { policy, warnings, writes, get: () => value };
}
function fixture(ios = false, storage = policyStore()) {
  const calls: unknown[] = [];
  const state = {
    remaining: 1, failObserve: false, failClear: false, pending: null as Promise<void> | null, tokenCalled: () => {},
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
    async setAutoServerRegistrationEnabledAsync(...args: unknown[]) {
      calls.push(['auto', ...args]);
      if (state.failClear) throw new Error('private SDK failure');
    },
    async getExpoPushTokenAsync(...args: unknown[]) {
      calls.push(['token', ...args]);
      state.tokenCalled();
      if (state.pending) await state.pending;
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
      if (state.failObserve) throw new Error('missing responses');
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
  return { calls, state, storage, client: new NativePush(sdk as unknown as typeof import('expo-notifications'), projectId, ios ? 'ios' : 'android', () => state.remaining > 0, storage.policy) };
}

test('web, missing build metadata, Expo Go and a missing module never load the adapter', async () => {
  // Skipping the project or FCM check would probe a module before it is safe to do so.
  const results = [nativePush(() => true, policyStore().policy)];
  extra.eas.projectId = projectId;
  results.push(nativePush(() => true, policyStore().policy));
  extra.fiboPushAndroid = true;
  platform.OS = 'web';
  results.push(nativePush(() => true, policyStore().policy));
  platform.OS = 'android';
  go = true;
  results.push(nativePush(() => true, policyStore().policy));
  go = false;
  results.push(nativePush(() => true, policyStore().policy));
  installed = true;
  // A stub which always returns null would also pass the five negative cases.
  const success = await nativePush(() => true, policyStore().policy)?.permission(false);
  expect({ results, success, environment }).toEqual({
    success: 'ok',
    results: [null, null, null, null, null],
    environment: [['go'], ['go'], ['module', 'ExpoPushTokenManager'], ['go'], ['module', 'ExpoPushTokenManager'], channel, ['check']],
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
    calls: [channel, ['check'], ['auto', false], channel, ['check'], ['request'], ['auto', false],
      channel, ['check'], ['auto', false], channel, ['auto', false]],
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

test('cold start and last opt-out clear persistent Expo registration, a second owner keeps it', async () => {
  // An unconditional disable leaks the last registration or breaks another opted-in pairing.
  const { client, state, calls } = fixture(true);
  state.remaining = 0;
  await client.reconcile();
  const cold = await client.obtain();
  state.remaining = 2;
  await client.reconcile();
  state.remaining = 1;
  await client.clearUnused();
  const oneLeft = [...calls];
  state.remaining = 0;
  await client.clearUnused();
  expect({ cold, oneLeft, calls }).toEqual({
    cold: 'permission',
    oneLeft: [['auto', false], ['auto', false], ['check']],
    calls: [['auto', false], ['auto', false], ['check'], ['auto', false]],
  });
});

test('a late Expo token acquisition cannot re-enable registration after opt-out or permission loss', async () => {
  // Omitting cleanup after getExpoPushTokenAsync resolves leaves its automatic true in place.
  for (const revoked of ['permission', 'opt-out']) {
    const { client, state, calls } = fixture(true);
    const queried = Promise.withResolvers<void>();
    const complete = Promise.withResolvers<void>();
    state.tokenCalled = () => queried.resolve();
    state.pending = complete.promise;
    const getting = client.obtain();
    await queried.promise;
    if (revoked === 'permission') state.granted = false;
    else state.remaining = 0;
    await client.reconcile();
    const before = [...calls];
    complete.resolve();
    const current = [['check'], category, ['token', { projectId }], ...(revoked === 'permission' ? [['check']] : []), ['auto', false]];
    expect({ result: await getting, before, calls }).toEqual({
      result: 'permission', before: current, calls: [...current, ['auto', false]],
    });
  }
});

test('permission refusal queues durable stops even on a disable-only host when local Expo cleanup fails', async () => {
  // Catching a failed SDK cleanup as missing build support would preserve true consent and skip the stop.
  const m = { id: 'mac', status: 'online', ops: ['pushdisable'],
    link: { key: new Uint8Array(32).fill(7), device: 'phone' } } as Machine;
  const key = createHmac('sha256', new Uint8Array(32).fill(7))
    .update('fibo push consent 1:["mac","phone"]').digest('hex');
  const original = policyStore().get();
  const paired = { ...original, push: { [key]: true, other: true, pending: false } };
  const { state, storage, client, calls } = fixture(true, policyStore(paired));
  state.failClear = true;
  state.granted = false;
  const denied = await client.permission(false);
  const pending = { ...paired, push: { [key]: false, other: false, pending: false } };
  const failed = { ...pending, pushCleanupPending: true };
  const peer = {
    relay: 'ws://alternate.invalid', ended: false,
    async request(...args: unknown[]) { calls.push(args); return { enabled: false }; },
  };
  const result = await sync(m, peer, storage.get(), 'zh', 0, () => client.obtain(), () => true);
  expect({ denied, result, writes: storage.writes, warnings: storage.warnings, calls }).toEqual({
    denied: 'permission', result: 'off', writes: [pending, failed], warnings: ['native'],
    calls: [['check'], ['auto', false], ['push', { enabled: false }]],
  });
  const cold = fixture(true, policyStore(failed));
  cold.state.remaining = 0;
  await cold.client.reconcile();
  expect({ writes: cold.storage.writes, warnings: cold.storage.warnings, calls: cold.calls }).toEqual({
    writes: [{ ...pending, pushCleanupPending: false }], warnings: [], calls: [['auto', false]],
  });
});

test('a late automatic Expo re-enable reports and persists cleanup failure until a successful retry', async () => {
  // Swallowing the late rejection would lose both the visible error and the next-start recovery marker.
  const { state, storage, client, calls } = fixture(true);
  const initial = storage.get();
  const began = Promise.withResolvers<void>();
  const finish = Promise.withResolvers<void>();
  state.tokenCalled = () => began.resolve();
  state.pending = finish.promise;
  const request = client.obtain();
  await began.promise;
  state.remaining = 0;
  await client.reconcile();
  state.failClear = true;
  finish.resolve();
  const result = await request;
  const pending = { ...initial, pushCleanupPending: true };
  const trace = [['check'], category, ['token', { projectId }], ['auto', false], ['auto', false]];
  expect({ calls, warnings: storage.warnings, writes: storage.writes, result })
    .toEqual({ calls: trace, warnings: ['native'], writes: [pending], result: 'permission' });
  state.failClear = false;
  await client.reconcile();
  expect({ calls, warnings: storage.warnings, writes: storage.writes }).toEqual({
    calls: [...trace, ['auto', false]], warnings: ['native'], writes: [pending, { ...pending, pushCleanupPending: false }],
  });
});

test('failed response observation leaves the app able to stop Expo and reconcile a later permission loss', async () => {
  // Returning early on a missing observer drops the cleanup reference and foreground listener.
  const { client, storage, calls, state } = fixture(true);
  const initial = storage.get();
  state.failObserve = true;
  const runtime = attachNative(client, () => false, () => { lifecycle.push(['receive']); },
    () => { lifecycle.push(['renew']); }, () => { lifecycle.push(['inactive']); });
  await runtime.cleanup.reconcile();
  state.remaining = 0;
  await runtime.cleanup.clearUnused();
  state.remaining = 1;
  state.granted = false;
  await onFocus('inactive');
  await onFocus('active');
  runtime.stop();
  expect({ driver: runtime.driver, lifecycle, calls, warnings: storage.warnings, writes: storage.writes }).toEqual({
    driver: null, lifecycle: [['watch', 'change'], ['inactive'], ['unwatch']],
    calls: [['handler', ['handleNotification']], ['observe', 'response'], ['handler', null],
      ['check'], ['auto', false], ['check'], ['auto', false]],
    warnings: [], writes: [{ ...initial, push: { a: false, b: false } }],
  });
});

test('a read-only settings file cannot hide a permission revocation or re-enable on recovery', async () => {
  // Letting a failed settings write erase the decision would skip the alternate stop
  // and expose the previous true during a later grant.
  const m = { id: 'mac', status: 'online', ops: ['pushdisable'],
    link: { key: new Uint8Array(32).fill(7), device: 'phone' } } as Machine;
  const key = createHmac('sha256', new Uint8Array(32).fill(7))
    .update('fibo push consent 1:["mac","phone"]').digest('hex');
  const initial: Settings = { ...policyStore().get(), push: { [key]: true } };
  const stopped: Settings = { ...initial, push: { [key]: false } };
  let saved = initial;
  let locked = true;
  const history: unknown[] = [];
  const policy = registrationPolicy({
    get: () => saved,
    async set(update) {
      const value = update(saved);
      history.push(['save', value]);
      if (locked) throw new Error('unwritable fixture');
      saved = value;
    },
  }, kind => history.push(['warn', kind]), () => history.push(['changed']));
  await policy.denied();
  const before = { disk: saved, effective: policy.effective(), blocked: policy.blocked(key) };
  const peer = {
    relay: 'ws://alternate.invalid', ended: false,
    async request(...args: unknown[]) { history.push(args); return { enabled: false }; },
  };
  const result = await sync(m, peer, policy.effective(), 'zh', 0,
    async () => { history.push(['unexpected token']); return 'token'; }, () => true);
  locked = false;
  await policy.retry();
  expect({ before, result, saved, effective: policy.effective(), blocked: policy.blocked(key), history }).toEqual({
    before: { disk: initial, effective: stopped, blocked: true },
    result: 'off', saved: stopped, effective: stopped, blocked: false,
    history: [['changed'], ['save', stopped], ['warn', 'storage'], ['push', { enabled: false }], ['save', stopped], ['changed']],
  });
});
