// All IDs and keys below are deterministic test vectors. No SDK or network in this file.
import './lang';
import { expect, test } from 'bun:test';
import { createHmac } from 'node:crypto';
import { join } from 'node:path';
import { type Peer, type Token, beforeDetach, choice, pairing, registrationAllowed, sync } from '../src/push/registration';
import { type ShownReview, type Tap, closeReview, openNotice, parseTap } from '../src/push/response';
import { deferredWords, reminderRings } from '../src/push/reminder';
import type { Card, Machine } from '../src/remote/types';
import type { Settings } from '../src/store/settings';

const key = new Uint8Array(32).fill(7);
const mac = (message: string) => createHmac('sha256', key).update(message).digest('hex');
const consent = mac('fibo push consent 1:["mac","phone"]');
const notice = '01'.repeat(16);
const proof = mac('fibo push 1:' + notice);
const claim = '02'.repeat(16);
const tap: Tap = { notice, proof, action: 'allow_once' };
const project = '00000000-0000-4000-8000-000000000001';
const token = 'ExpoPushToken[unit_test_only]';
const target = { terminal: 'pty', session: 'owner', turn: 'turn-1' };
const question = 'src/lib.rs';
const instance = 'original-read';
const approval = { claim, instance, question, subject: question, kind: 'read', detail: '', path: '/fixture/src/lib.rs' };
const event = { notice, device: 'phone', kind: 'approval', expires: 1100, ...target, approval };
const ask = { session: 'owner', turn: 'turn-1', instance, question, kind: 'read', subject: question };
const card: Card = {
  id: 'pty', space: 'fixtures', cwd: '/fixture', tab: 'demo', phase: 'waiting',
  session: 'owner', turn: 'turn-1', approval: question, wait_instance: instance, status: 'waiting',
};
const notify = { approval: true, waiting: false, error: true, done: false, quiet: true };
const settings: Settings = { appearance: 'dark', language: 'auto', confirmDanger: true, notify, push: { [consent]: true } };
const machine: Machine = {
  id: 'mac', name: 'Computer', status: 'online', role: 'answer',
  link: { relay: 'wss://relay.invalid', key, device: 'phone', code: new Uint8Array(32), machine: 'mac', name: 'Computer' },
  cards: [card], spaces: {}, todos: [], ops: ['push', 'pushopen', 'ask', 'answer', 'approvalscope', 'pushanswer'],
};
const opened = ['pushopen', { notice, action: 'allow_once' }];
const checked = ['ask', target];
const answered = ['pushanswer', {
  claim, ...target, question, subject: question, detail: '', path: '/fixture/src/lib.rs', request: 'push-' + notice,
}];

test('consent is private to the pairing, not just the machine ID', () => {
  const original = { ...settings, push: {} };
  const changed = { ...machine, link: { ...machine.link, device: 'other' } };
  const newKey = new Uint8Array(32).fill(8);
  const replaced = { ...machine, link: { ...machine.link, key: newKey } };
  // Dropping the device ID or key would silently transfer a saved opt-in.
  expect([pairing(machine), pairing(changed), pairing(replaced)]).toEqual([
    consent, mac('fibo push consent 1:["mac","other"]'),
    createHmac('sha256', newKey).update('fibo push consent 1:["mac","phone"]').digest('hex'),
  ]);
  expect([choice(original, consent, true), choice(settings, consent, false), choice(settings, consent, undefined), original])
    .toEqual([settings, { ...settings, push: { [consent]: false } }, { ...settings, push: {} }, { ...settings, push: {} }]);
});

type Enrollment = {
  machine?: Machine; prefs?: Settings; relay?: string; token?: Token; reply?: unknown;
  ended?: boolean; replaced?: boolean;
};
async function enroll(input: Enrollment = {}) {
  const calls: unknown[] = [];
  let current = true;
  const peer: Peer = {
    relay: input.relay ?? 'wss://relay.invalid', ended: input.ended ?? false,
    async request(...args) {
      calls.push(args);
      if (input.reply instanceof Error) throw input.reply;
      return input.reply ?? { enabled: true };
    },
  };
  const status = await sync(input.machine ?? machine, peer, input.prefs ?? settings, 'zh', 480, async () => {
    calls.push(['obtain']);
    if (input.replaced) current = false;
    return input.token ?? { token, project };
  }, () => current);
  return { status, calls };
}

test('old settings, stale sessions and a missing capability never request a token', async () => {
  // A capability or default-consent bypass would call obtain or send push.
  const cases = [
    { prefs: { ...settings, push: {} } },
    { machine: { ...machine, status: 'offline' as const } },
    { machine: { ...machine, ops: ['push'] } },
    { machine: { ...machine, ops: ['pushopen'] } },
    { relay: 'ws://relay.invalid' },
    { ended: true },
  ];
  expect(await Promise.all(cases.map(enroll))).toEqual([
    { status: 'off', calls: [] }, { status: 'offline', calls: [] },
    { status: 'unsupported', calls: [] }, { status: 'unsupported', calls: [] },
    { status: 'unsupported', calls: [] }, { status: 'unsupported', calls: [] },
  ]);
});

test('only delivery preferences cross the wire and registration requires the matching acknowledgement', async () => {
  const calls = [['obtain'], ['push', { enabled: true, token, project, notify, language: 'zh', utc_offset: 480 }]];
  // Forwarding local security settings or assuming any successful RPC registered breaks this.
  expect(await Promise.all([
    enroll(), enroll({ reply: { enabled: false } }), enroll({ reply: {} }), enroll({ reply: new Error(token) }),
  ])).toEqual([
    { status: 'registered', calls }, { status: 'failed', calls }, { status: 'failed', calls }, { status: 'failed', calls },
  ]);
});

test('revocation works without a token and a lost acknowledgement stays pending', async () => {
  const prefs = { ...settings, push: { [consent]: false } };
  const off = ['push', { enabled: false }];
  // Removing consent too early or requesting an OS token to turn off would change this trace.
  expect(await Promise.all([
    enroll({ prefs, reply: { enabled: false } }), enroll({ prefs, reply: new Error('offline') }),
    enroll({ prefs, machine: { ...machine, status: 'offline' } }), enroll({ token: 'permission', reply: { enabled: false } }),
    enroll({ token: 'permission', reply: { enabled: true } }), enroll({ token: 'permission', reply: new Error('lost') }),
  ])).toEqual([
    { status: 'off', calls: [off] }, { status: 'revoking', calls: [off] },
    { status: 'revoking', calls: [] }, { status: 'permission', calls: [['obtain'], off] },
    { status: 'revoking', calls: [['obtain'], off] }, { status: 'revoking', calls: [['obtain'], off] },
  ]);
});

test('a token arriving after replacement, malformed delivery data and missing native support fail closed', async () => {
  // Removing the post-await current() check sends a token to a replaced pairing.
  expect(await Promise.all([
    enroll({ replaced: true }), enroll({ token: { token: 'not-a-token', project } }), enroll({ token: 'build' }), enroll({ token: 'token' }),
  ])).toEqual([
    { status: 'failed', calls: [['obtain']] }, { status: 'token', calls: [['obtain']] },
    { status: 'build', calls: [['obtain']] }, { status: 'token', calls: [['obtain']] },
  ]);
});

test('the only recognized tap forms use a fixed data shape, action and category', () => {
  const data = { fibo: 1, notice, proof };
  const read = (value: unknown, action = 'fiboAllowOnce', category = 'fiboApproval') => parseTap(value, action, category, 'default');
  // Accepting arbitrary URL payloads or an unknown action as approval breaks these complete parses.
  expect([
    read(data), read(data, 'default', ''), read(data, 'arbitrary'), read(data, 'fiboAllowOnce', 'other'),
    read({ ...data, url: 'mooring://pair' }), read({ ...data, fibo: 2 }), read({ ...data, notice: 'short' }),
    read({ ...data, proof: 'x'.repeat(64) }), read(null), read({ ...data, terminal: 'pty' }),
  ]).toEqual([tap, { ...tap, action: 'open' }, null, null, null, null, null, null, null, null]);
});

function fixture() {
  const calls: unknown[] = [];
  const peer: Peer = {
    relay: 'https://relay.invalid', ended: false,
    async request(...args) {
      calls.push(args);
      const next = state.replies.shift();
      if (next instanceof Error) throw next;
      if (!next) throw new Error('Unexpected extra network call');
      return next;
    },
  };
  const state = {
    replies: [event, ask, ask, { allowed: true }] as unknown[], peer, settings, machine,
    now: 1000, foreground: true,
  };
  return {
    state, calls,
    open: (action: Tap = tap) => openNotice(action, () => state.foreground ? state : null, () => state.now),
  };
}

test('an authenticated tap only prepares a review, then one explicit foreground confirmation writes once', async () => {
  const { calls, open } = fixture();
  const result = await open();
  if (!result || !('review' in result)) throw new Error('No review');
  const { confirm, current, ...fields } = result.review;
  // Sending before confirmation, taking a raw terminal-key path, or dropping the single-use claim changes the trace.
  expect({ fields, current: current(), calls }).toEqual({
    fields: {
      machine: 'mac', name: 'Computer', card, expires: 1100, path: '/fixture/src/lib.rs',
      ask: { known: true, subject: question, detail: '', kind: 'read', note: '', always: '', truncated: false },
    },
    current: true, calls: [opened, checked],
  });
  expect({ results: await Promise.all([confirm(), confirm()]), calls })
    .toEqual({ results: ['sent', 'expired'], calls: [opened, checked, checked, answered] });
});

test('a late receipt only closes its own sheet and never invalidates another open', async () => {
  const result = await fixture().open();
  if (!result || !('review' in result)) throw new Error('No review');
  const first = { at: 1, value: result.review };
  const second = { at: 2, value: result.review };
  const visit = { current: first.at };
  let shown: ShownReview | null = first;
  const show = (update: (current: ShownReview | null) => ShownReview | null) => { shown = update(shown); };
  const snapshot = () => [shown?.at ?? null, visit.current];
  const receipt = Promise.withResolvers<void>();
  const late = receipt.promise.then(() => closeReview(first, visit, show));
  visit.current = second.at;
  shown = second;
  receipt.resolve();
  await late;
  expect(snapshot()).toEqual([2, 2]);
  closeReview(second, visit, show);
  expect(snapshot()).toEqual([null, 3]);

  // A newer tap may still be opening, or fail. The visible sheet must remain dismissible.
  shown = second;
  closeReview(second, visit, show);
  expect(snapshot()).toEqual([null, 3]);
});

test('closing a review invalidates its visit before the queued update runs', async () => {
  const result = await fixture().open();
  if (!result || !('review' in result)) throw new Error('No review');
  const sheet = { at: 1, value: result.review };
  const visit = { current: sheet.at };
  const queued: Array<(current: ShownReview | null) => ShownReview | null> = [];
  closeReview(sheet, visit, update => queued.push(update));
  expect(visit.current).toBe(2);

  // A new tap clears the old sheet before opening its own. Replaying a state update must be pure.
  const next = { at: ++visit.current, value: result.review };
  expect(queued[0](null)).toBeNull();
  expect(queued[0](next)).toBe(next);
  expect(visit.current).toBe(3);
});

test('default taps can only open the matching live conversation for each supported event', async () => {
  // A generic open-to-approve fallback would produce another request or a review in this loop.
  for (const [kind, status] of [['approval', 'waiting'], ['waiting', 'waiting'], ['error', 'error'], ['done', 'review']]) {
    const { state, open, calls } = fixture();
    state.settings = { ...settings, notify: { ...notify, waiting: true, done: true } };
    state.machine = { ...machine, role: 'view', ops: ['push', 'pushopen'],
      cards: [{ ...card, status, approval: kind === 'approval' ? question : null }] };
    state.replies = [{ ...event, kind, approval: undefined }];
    expect({ result: await open({ ...tap, action: 'open' }), calls }).toEqual({
      result: { chat: { machine: 'mac', terminal: 'pty' } }, calls: [['pushopen', { notice, action: 'open' }]],
    });
  }
});

test('a reminder opens with its kind off, as long as any alert of yours is on', async () => {
  const results = [];
  for (const [reminder, waiting] of [[true, true], [false, true], [true, false]]) {
    const { state, open } = fixture();
    state.settings = { ...settings, notify: { ...notify, waiting, error: false, done: false } };
    state.machine = { ...machine, role: 'view', ops: ['push', 'pushopen'], cards: [{ ...card, status: 'paused', approval: null }] };
    state.replies = [{ ...event, kind: 'done', approval: undefined, ...(reminder && { reminder }) }];
    results.push(await open({ ...tap, action: 'open' }));
  }
  expect(results).toEqual([{ chat: { machine: 'mac', terminal: 'pty' } }, null, null]);
});

test('a swipe to 稍后提醒 promises a ring only when one will come', () => {
  const m = { ...machine, ops: [...machine.ops, 'pushreminder'] };
  const on = { approval: true, waiting: true, error: false, done: false, quiet: false };
  const noon = 12 * 60;
  expect(reminderRings(m, 'registered', on, noon)).toBe(true);
  // An older computer, a phone not enrolled, only approvals wanted, and the quiet hours' edges.
  expect(reminderRings(machine, 'registered', on, noon)).toBe(false);
  for (const status of ['off', 'offline', 'revoking', 'syncing'] as const) expect(reminderRings(m, status, on, noon)).toBe(false);
  expect(reminderRings(m, 'registered', { ...on, waiting: false }, noon)).toBe(false);
  const quiet = { ...on, quiet: true };
  expect([7 * 60 + 59, 8 * 60, 22 * 60 + 59, 23 * 60].map((at) => reminderRings(m, 'registered', quiet, at))).toEqual([false, true, true, false]);
  // Quiet hours count from when it comes back, an hour on, not from the swipe.
  const evening = new Date(2026, 11, 24, 22, 30).getTime();
  expect(deferredWords(m, 'registered', quiet, true, evening)).toBe('先放一边，一小时后回到首页，不会响');
  expect(deferredWords(m, 'registered', on, true, evening)).toBe('一小时后再提醒你');
  // One in no terminal: the computer has nothing to ring for.
  expect(deferredWords(m, 'registered', on, false, evening)).toBe('先放一边，一小时后回到首页，不会响');
});

test('an unauthenticated proof, disabled pairing or insufficient permission never resolves a notice', async () => {
  // Dropping HMAC, role or opt-in validation exposes an otherwise private lookup.
  const attempts: unknown[] = [];
  for (const change of [
    { machine: { ...machine, role: 'view' as const } }, { settings: { ...settings, push: {} } },
    { settings: { ...settings, notify: { ...notify, approval: false } } }, { foreground: false },
    { machine: { ...machine, ops: ['push', 'pushopen', 'ask', 'approvalscope', 'answer'] } },
    { machine: { ...machine, ops: ['push', 'pushopen', 'ask', 'pushanswer', 'answer'] } },
  ]) {
    const { state, calls, open } = fixture();
    Object.assign(state, change);
    attempts.push({ result: await open(), calls });
  }
  const { calls, open } = fixture();
  attempts.push({ result: await open({ ...tap, proof: '00'.repeat(32) }), calls });
  expect(attempts).toEqual(Array.from({ length: 7 }, () => ({ result: null, calls: [] })));
});

test('mismatched owner, turn, expiry, claim, action and target never reach the approval read', async () => {
  // Each variant kills omission of its corresponding scope or safe-read guard.
  for (const change of [
    { device: 'other' }, { session: 'other' }, { terminal: 'other' }, { turn: 'next' },
    { notice: 'ff'.repeat(16) }, { expires: 1000 }, { expires: 1301 }, { kind: 'waiting' },
    { approval: undefined }, { approval: { ...approval, kind: 'bash' } },
    { approval: { ...approval, instance: undefined } }, { approval: { ...approval, instance: 'earlier-read' } },
    { approval: { ...approval, question: 'other' } }, { approval: { ...approval, path: '' } },
    { approval: { ...approval, claim: '' } }, { approval: { ...approval, truncated: true } },
    { approval: { ...approval, always: true } }, { approval: { ...approval, detail: 'incomplete' } },
  ]) {
    const { state, open, calls } = fixture();
    state.replies[0] = { ...event, ...change };
    expect({ result: await open(), calls }).toEqual({ result: null, calls: [opened] });
  }
});

test('the approved prompt must match a scoped ask at inspection and again at dispatch', async () => {
  // Removing either ask read, or comparing only question text, fails a full two-stage check.
  for (const change of [
    { session: 'other' }, { turn: 'other' }, { question: 'other' }, { kind: 'bash' },
    { instance: 'next-read' }, { instance: undefined },
    { subject: 'different' }, { detail: 'new contents' }, { truncated: true },
  ]) {
    const unreadable = fixture();
    unreadable.state.replies[1] = { ...ask, ...change };
    expect({ result: await unreadable.open(), calls: unreadable.calls }).toEqual({ result: null, calls: [opened, checked] });
    const { state, calls, open } = fixture();
    state.replies[2] = { ...ask, ...change };
    const result = await open();
    if (!result || !('review' in result)) throw new Error('No review');
    expect({ result: await result.review.confirm(), calls }).toEqual({ result: 'expired', calls: [opened, checked, checked] });
  }
});

test('a review expires on pairing, connection, focus, permission, deadline or card changes', async () => {
  // Checking the owner only at open would allow a stale review through after a reconnect.
  for (const change of [
    { machine: { ...machine, link: { ...machine.link, device: 'other' } } },
    { machine: { ...machine, role: 'view' } }, { machine: { ...machine, cards: [{ ...card, turn: 'next' }] } },
    { machine: { ...machine, cards: [{ ...card, approval: 'another' }] } },
    { machine: { ...machine, cards: [{ ...card, wait_instance: 'next-read' }] } },
    { machine: { ...machine, cards: [{ ...card, wait_instance: undefined }] } },
    { machine: { ...machine, cards: [{ ...card, session: 'other' }] } }, { machine: { ...machine, cards: [] } },
    { settings: { ...settings, push: {} } }, { foreground: false }, { now: 1100 }, { peer: null },
  ]) {
    const { state, calls, open } = fixture();
    const result = await open();
    if (!result || !('review' in result)) throw new Error('No review');
    Object.assign(state, change);
    if (!state.peer) state.peer = { ...fixture().state.peer };
    expect({ live: result.review.current(), result: await result.review.confirm(), calls })
      .toEqual({ live: false, result: 'expired', calls: [opened, checked] });
  }
});

test('missing approval receipts never become success, retries or generic answers', async () => {
  // An automatic retry, success-on-error or unguarded fallback changes the result and full wire trace.
  for (const reply of [{}, { allowed: false }, new Error('lost reply')]) {
    const { state, calls, open } = fixture();
    state.replies[3] = reply;
    const result = await open();
    if (!result || !('review' in result)) throw new Error('No review');
    expect({ first: await result.review.confirm(), retry: await result.review.confirm(), calls })
      .toEqual({ first: 'uncertain', retry: 'expired', calls: [opened, checked, checked, answered] });
  }
});

test('isolated native push adapter and action checks must all pass', async () => {
  // Each mutation named in native/push.ts produces a nonzero subprocess exit.
  const proc = Bun.spawn([process.execPath, 'test', join(import.meta.dir, 'native/push.ts')], { stdout: 'pipe', stderr: 'pipe' });
  const [code, out, err] = await Promise.all([proc.exited, new Response(proc.stdout).text(), new Response(proc.stderr).text()]);
  expect({ code, errors: code ? out + err : '' }).toEqual({ code: 0, errors: '' });
});

test('source builds explicitly suppress automatic APNs, and opted-in builds keep platform credentials out of extra', () => {
  // Without the explicit false, Expo autolinking injects an APNs entitlement in an unconfigured build.
  const configure = require('../app.config.js') as (value: { config: object }) => unknown;
  const before = [process.env.FIBO_PUSH_PROJECT_ID, process.env.FIBO_PUSH_GOOGLE_SERVICES_FILE];
  const config = { plugins: ['expo-router'], android: { package: 'test.fibo' }, extra: { keep: 7 } };
  try {
    delete process.env.FIBO_PUSH_PROJECT_ID;
    delete process.env.FIBO_PUSH_GOOGLE_SERVICES_FILE;
    expect(configure({ config })).toEqual({
      ...config, plugins: ['expo-router', ['expo-notifications', { enableRemoteNotifications: false }]],
    });
    process.env.FIBO_PUSH_PROJECT_ID = project;
    const notifications = ['expo-notifications', { defaultChannel: 'fibo' }];
    expect(configure({ config })).toMatchObject({ plugins: ['expo-router', notifications] });
    process.env.FIBO_PUSH_GOOGLE_SERVICES_FILE = 'fixture-google-services.json';
    expect(configure({ config })).toEqual({
      plugins: ['expo-router', notifications, './plugins/withApprovalNotifications'],
      android: { package: 'test.fibo', googleServicesFile: 'fixture-google-services.json' },
      extra: { keep: 7, eas: { projectId: project }, fiboPushAndroid: true, fiboPushIos: true },
    });
  } finally {
    const names = ['FIBO_PUSH_PROJECT_ID', 'FIBO_PUSH_GOOGLE_SERVICES_FILE'];
    names.forEach((name, index) => {
      if (before[index] === undefined) delete process.env[name];
      else process.env[name] = before[index];
    });
  }
});

test('Android prebuild keeps one private FCM handler across repeated runs and preserves other services', async () => {
  const configure = require('../plugins/withApprovalNotifications');
  const { manifest } = configure({}).mods.android;
  const other = { $: { 'android:name': '.OtherService' } };
  const app = { $: { 'android:name': '.MainApplication' }, service: [other] };
  const modResults = { manifest: { application: [app] } };
  const modRequest = { projectRoot: process.cwd(), platform: 'android', modName: 'manifest' };
  const first = await manifest({ modResults, modRequest });
  const second = await manifest({ modResults: first.modResults, modRequest });
  expect(second.modResults.manifest.application[0].service).toEqual([other, {
    $: { 'android:name': '.ApprovalMessagingService', 'android:exported': 'false' },
    'intent-filter': [{ action: [{ $: { 'android:name': 'com.google.firebase.MESSAGING_EVENT' } }] }],
  }]);
});

test('an authenticated alternate relay can stop a subscription without a push token or delivery capability', async () => {
  // Requiring a delivery-ready relay on the stop path would leave the registration intact.
  const prefs = { ...settings, push: { [consent]: false } };
  const input = { machine: { ...machine, ops: ['pushdisable'] }, relay: 'ws://relay.invalid' };
  expect(await Promise.all([
    enroll({ ...input, prefs, reply: { enabled: false } }),
    enroll(input), enroll({ ...input, prefs, machine: { ...machine, ops: [] } }),
  ])).toEqual([
    { status: 'off', calls: [['push', { enabled: false }]] },
    { status: 'unsupported', calls: [] }, { status: 'revoking', calls: [] },
  ]);
});

test('removal freezes permission and token renewals until the original host confirms its opt-out', async () => {
  // Allowing either a pending permission or a late token to continue would send an extra enable.
  const calls: unknown[] = [];
  const pending = Promise.withResolvers<Token>();
  const off = Promise.withResolvers<unknown>();
  const disabling = Promise.withResolvers<void>();
  const peer: Peer = {
    relay: 'wss://relay.invalid', ended: false,
    async request(...args) { calls.push(args); disabling.resolve(); return off.promise; },
  };
  const allowed = registrationAllowed(consent);
  const tokenRead = sync(machine, peer, settings, 'zh', 480, () => {
    calls.push(['obtain']);
    return pending.promise;
  }, () => true);
  const ops = {
    current: () => machine, connection: () => peer,
    save: async (flag: false | undefined) => { calls.push(['save', flag]); },
    confirmLocal: async () => { calls.push(['warn']); return true; },
  };
  const removing = beforeDetach(machine, ops).then(value => { calls.push(['remove', value]); });
  await disabling.promise;
  const duplicate = await beforeDetach(machine, ops);
  const before = [...calls];
  off.resolve({ enabled: false });
  await removing;
  pending.resolve({ token, project });
  expect({ before, calls, duplicate, late: await tokenRead, allowed: allowed() }).toEqual({
    before: [['obtain'], ['save', false], ['push', { enabled: false }]],
    calls: [['obtain'], ['save', false], ['push', { enabled: false }], ['save', undefined], ['remove', true]],
    duplicate: false, late: 'failed', allowed: false,
  });
});

test('a sent registration settles before removal, including after an authenticated route change', async () => {
  // Sending an opt-out ahead of the first in-flight register could leave that register last.
  const calls: unknown[] = [];
  const sent = Promise.withResolvers<void>();
  const answer = Promise.withResolvers<unknown>();
  const old: Peer = {
    relay: 'wss://first.invalid', ended: false,
    async request(...args) { calls.push(['old', ...args]); sent.resolve(); return answer.promise; },
  };
  const alternate: Peer = {
    relay: 'ws://alternate.invalid', ended: false,
    async request(...args) { calls.push(['alternate', ...args]); return { enabled: false }; },
  };
  const renewal = sync(machine, old, settings, 'zh', 480, async () => ({ token, project }), () => true);
  await sent.promise;
  const removing = beforeDetach(machine, {
    current: () => ({ ...machine, ops: ['pushdisable'] }), connection: () => alternate,
    save: async flag => { calls.push(['save', flag]); },
    confirmLocal: async () => { calls.push(['warn']); return false; },
  });
  await Promise.resolve();
  const before = [...calls];
  answer.resolve({ enabled: true });
  const registered = ['old', 'push', { enabled: true, token, project, notify, language: 'zh', utc_offset: 480 }];
  expect({ before, allowed: await removing, renewal: await renewal, calls }).toEqual({
    before: [registered, ['save', false]], allowed: true, renewal: 'failed',
    calls: [registered, ['save', false], ['alternate', 'push', { enabled: false }], ['save', undefined]],
  });
});

test('offline and unacknowledged removal require a second decision and never transfer it to a replacement', async () => {
  // Treating errors, mismatched ACKs or a user rejection as confirmation would forget a live pairing.
  for (const reason of ['offline', 'lost', 'wrong', 'replaced', 'explicit']) {
    let current = machine;
    const calls: unknown[] = [];
    const peer: Peer = {
      relay: 'wss://relay.invalid', ended: false,
      async request(...args) {
        calls.push(args);
        if (reason === 'lost') throw new Error('disconnected');
        return { enabled: true };
      },
    };
    const result = await beforeDetach(machine, {
      current: () => current,
      connection: () => reason === 'offline' ? null : peer,
      save: async flag => { calls.push(['save', flag]); },
      confirmLocal: async () => {
        calls.push(['warn']);
        if (reason === 'replaced') current = { ...machine, link: { ...machine.link, device: 'other' } };
        return reason === 'explicit' || reason === 'replaced';
      },
    });
    expect({ result, calls }).toEqual({
      result: reason === 'explicit',
      calls: [['save', false], ...(reason === 'offline' ? [] : [['push', { enabled: false }]]), ['warn']],
    });
  }
});
