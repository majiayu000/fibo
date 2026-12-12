// All IDs and keys below are deterministic test vectors. No SDK or network in this file.
import { expect, test } from 'bun:test';
import { createHmac } from 'node:crypto';
import { join } from 'node:path';
import { type Peer, type Token, choice, pairing, sync } from '../src/push/registration';
import { type Tap, openNotice, parseTap } from '../src/push/response';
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
const approval = { claim, question, subject: question, kind: 'read', detail: '', path: '/fixture/src/lib.rs' };
const event = { notice, device: 'phone', kind: 'approval', expires: 1100, ...target, approval };
const ask = { session: 'owner', turn: 'turn-1', question, kind: 'read', subject: question };
const card: Card = {
  id: 'pty', space: 'fixtures', cwd: '/fixture', tab: 'demo', phase: 'waiting',
  session: 'owner', turn: 'turn-1', approval: question, status: 'waiting',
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
  ])).toEqual([
    { status: 'off', calls: [off] }, { status: 'revoking', calls: [off] },
    { status: 'revoking', calls: [] }, { status: 'permission', calls: [['obtain'], off] },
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
    process.env.FIBO_PUSH_GOOGLE_SERVICES_FILE = 'fixture-google-services.json';
    expect(configure({ config })).toEqual({
      plugins: ['expo-router', ['expo-notifications', { defaultChannel: 'fibo' }]],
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
