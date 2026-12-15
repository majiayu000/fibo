// The mode that stops asking: a second confirmation first, and only then the field
// the computer wants. Anything else that goes through here cannot carry it.
import { beforeEach, expect, mock, test } from 'bun:test';
import { rn } from './rn';

const sent: any[] = [];
let answer = true;
const asked: string[] = [];
mock.module('react-native', () =>
  rn({
    Platform: { OS: 'ios' },
    Alert: {
    alert: (title: string, detail: string, buttons: { text: string; onPress?: () => void }[]) => {
      asked.push(`${title}\n${detail}`);
      buttons[answer ? 1 : 0].onPress?.();
    },
    },
  }),
);
mock.module('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {}, deleteItemAsync: async () => {} }));
mock.module('../src/store/quota', () => ({ forgetQuota: async () => undefined }));
mock.module('../src/store/settings', () => ({ settings: { get: () => ({ confirmDanger: true }) }, readSettings: async () => ({ confirmDanger: true }) }));
const hub = await import('../src/remote/hub');
const { switchMode } = await import('../src/actions');
const {
  FULL_CONFIRM,
  FULL_WORDS,
  canProbeLivePermission,
  currentMode,
  hasEffort,
  isFull,
  kindName,
  resolvePermission,
  rowSaysFull,
} = await import('../src/ui/modes');

const FULL = { key: 'bypassPermissions', label: FULL_WORDS, full: true };
const PLAIN = { key: 'plan', label: '只做计划' };
const target = { session: 'conversation-one', turn: 'turn-seven' };

/** A machine that keeps what it was asked; `named` adds a request id each write. */
class Fake {
  ended = null;
  async request(op: string, fields: any = {}) {
    if (op === 'hello') return { version: 2, role: 'full', ops: ['setmode', 'agentcontrol'], machine: { name: 'mac' }, os: 'macos' };
    if (op === 'setmode') sent.push({ op, ...fields });
    return { terminals: [], spaces: [] };
  }
  async stream() {
    return { stream: 1, close: async () => undefined };
  }
  onEnded() {}
  close() {}
}

beforeEach(async () => {
  sent.length = 0;
  asked.length = 0;
  answer = true;
  hub.stage([{ machine: 'modes-m', name: 'mac' } as any], async () => new Fake() as any);
  await hub.start();
  await new Promise((go) => setTimeout(go, 5));
});

const plain = () => sent.map(({ request, ...rest }) => rest);

test('an ordinary mode carries its captured session and turn without a confirmation', async () => {
  expect(await switchMode('modes-m', 't', target, 'permission', PLAIN)).toBe(true);
  expect(asked).toEqual([]);
  expect(plain()).toEqual([{ op: 'setmode', terminal: 't', ...target, kind: 'permission', choice: 'plan' }]);
});

test('a model never asks and never carries it', async () => {
  await switchMode('modes-m', 't', target, 'model', { key: 'Sonnet 5.5', label: 'Sonnet 5.5' });
  expect(asked).toEqual([]);
  expect(sent[0].allow_full).toBeUndefined();
});

test('the full mode says what it means first, and no is no', async () => {
  answer = false;
  expect(await switchMode('modes-m', 't', target, 'permission', FULL)).toBe(false);
  expect(sent).toEqual([]);
  expect(asked[0]).toContain('不再问你');
  expect(asked[0]).toContain(FULL_CONFIRM.title);
});

test('confirmed, it carries allow_full', async () => {
  expect(await switchMode('modes-m', 't', target, 'permission', FULL)).toBe(true);
  expect(sent[0].allow_full).toBe(true);
  expect(sent[0].choice).toBe('bypassPermissions');
});

test('a host flag marks permission independently of display words', () => {
  expect(isFull(true)).toBe(true);
  expect(isFull(false)).toBe(false);
  expect(isFull(undefined)).toBe(false);
  expect(isFull(null)).toBe(false);
});

test('a row says it only when it is the exception', () => {
  const full = { permission: 'Fully allowed', permission_full: true };
  const asks = { permission: FULL_WORDS, permission_full: false };
  expect(rowSaysFull(full, [full, full])).toBe(false);
  expect(rowSaysFull(full, [full, asks])).toBe(true);
  expect(rowSaysFull(full, [full, { permission_full: null }])).toBe(false);
  expect(rowSaysFull(asks, [full, asks])).toBe(false);
});

test('an effort goes as its own kind, and the host says whether it is offered', async () => {
  expect(await switchMode('modes-m', 't', target, 'effort', { key: 'xhigh', label: 'xhigh' })).toBe(true);
  expect(asked).toEqual([]);
  expect(plain()).toEqual([{ op: 'setmode', terminal: 't', ...target, kind: 'effort', choice: 'xhigh' }]);
  expect(kindName('effort')).toBe('强度');
  expect([hasEffort({ steer: false, send_now: false, effort: true }), hasEffort({ steer: true, send_now: true, effort: true }), hasEffort({ steer: false, send_now: false, effort: false }), hasEffort(undefined)]).toEqual([true, true, false, false]);
});

// 2026-11-18 real-device finding (L71): after approving a plan, Claude returned to manual
// mode while the card lagged on 「只做计划」; the sheet row must follow the live mode and
// automatically retire any local reading once the server card, turn, or session moves on.
test('live permission sync fixes stale plan-mode card lag and retires when server moves on', () => {
  const staleCard = { permission: '只做计划', permission_full: false };
  expect(resolvePermission(staleCard, null, 's1', 't1')).toEqual({
    permission: '只做计划',
    permissionFull: false,
  });

  const cur = currentMode({
    options: [
      { key: 'manual', label: '逐个确认', current: true, full: false },
      { key: 'plan', label: '只做计划', current: false, full: false },
    ],
  });
  expect(cur?.label).toBe('逐个确认');

  const live = {
    session: 's1',
    forTurn: 't1',
    cardPermission: '只做计划',
    cardPermissionFull: false,
    label: cur!.label,
    full: !!cur!.full,
  };
  // While the card still lags on the exact snapshot it was observed against, live wins.
  expect(resolvePermission(staleCard, live, 's1', 't1')).toEqual({
    permission: '逐个确认',
    permissionFull: false,
  });
  // Once the server card updates to a newer mode, the stale local override is discarded.
  expect(resolvePermission({ permission: '自动接受编辑', permission_full: false }, live, 's1', 't1')).toEqual({
    permission: '自动接受编辑',
    permissionFull: false,
  });
  expect(resolvePermission({ permission: '全部放行', permission_full: true }, live, 's1', 't1')).toEqual({
    permission: '全部放行',
    permissionFull: true,
  });
  // A new turn or another session also discards the old local reading.
  expect(resolvePermission(staleCard, live, 's1', 't2')).toEqual({
    permission: '只做计划',
    permissionFull: false,
  });
  expect(resolvePermission(staleCard, live, 's2', 't1')).toEqual({
    permission: '只做计划',
    permissionFull: false,
  });
});

test('silent permission probing only runs for idle Claude sessions without dialogs', () => {
  expect(canProbeLivePermission({ agent: 'claude', phase: 'idle' }, true, true)).toBe(true);
  expect(canProbeLivePermission({ agent: 'codex', phase: 'idle' }, true, true)).toBe(false);
  expect(canProbeLivePermission({ agent: 'claude', phase: 'working' }, true, true)).toBe(false);
  expect(canProbeLivePermission({ agent: 'claude', phase: 'waiting', waiting: 'q' }, true, true)).toBe(false);
  expect(canProbeLivePermission({ agent: 'claude', phase: 'idle', approval: 'Do you want?' }, true, true)).toBe(false);
  expect(canProbeLivePermission({ agent: 'claude', phase: 'idle', trust: {} }, true, true)).toBe(false);
  expect(canProbeLivePermission({ agent: 'claude', phase: 'idle' }, false, true)).toBe(false);
  expect(canProbeLivePermission({ agent: 'claude', phase: 'idle' }, true, false)).toBe(false);
});
