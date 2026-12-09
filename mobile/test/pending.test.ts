import { afterEach, expect, jest, test } from 'bun:test';
import { addPending, beginQueuedNow, pendingDisplayMatches, pendingFor, queuedNowReceipt, retireLogged, schedulePendingExpiry, updatePending, type Pending } from '../src/store/pending';

const draft = { text: '先看测试', at: 100, after: 3, generation: 'a' } as const;
const target = (terminal: string, session: string, device = 'first', machine = 'mac') => ({ machine, device, terminal, session });

test('a bubble stays in its own conversation when the same terminal is reused', () => {
  const a = target('t', 's1');
  const b = target('t', 's2');
  const first = addPending(a, { ...draft, how: 'queue' });
  updatePending(a, queuedNowReceipt(pendingFor(a)));
  expect(pendingFor(target('t', 's1', 'first', 'other-mac'))).toEqual([]);
  expect(pendingFor(b)).toEqual([]);
  const second = addPending(b, draft);
  const third = addPending(b, draft);
  updatePending(b, (p) => p.filter((x) => x.id !== second));
  expect(pendingFor(a)).toEqual([{ ...draft, id: first, how: 'queue', now: true }]);
  expect(pendingFor(b)).toEqual([{ ...draft, id: third }]);
});

test('an unchanged list keeps its identity, so the screen does not redraw', () => {
  const quiet = target('quiet', 's');
  const before = pendingFor(quiet);
  updatePending(quiet, (p) => p.filter(() => true));
  expect(pendingFor(quiet)).toBe(before);
});

test('waiting bubbles and their settlement belong to the device that sent them', () => {
  const a = target('same-pane', 'same-session');
  const b = target('same-pane', 'same-session', 'replacement');
  const unknown = { ...a, device: undefined };
  const id = addPending(a, { ...draft, pictures: 1 });
  expect(pendingFor({ ...a })).toEqual([{ ...draft, pictures: 1, id }]);
  expect(pendingFor(b)).toEqual([]);
  addPending(unknown, draft);
  expect(pendingFor(unknown)).toEqual([]);

  const replacement = addPending(b, { ...draft, pictures: 1 });
  const row = { role: 'user', seq: 4, at: 100, text: `${draft.text}[Image #1]` };
  updatePending(a, (p) => retireLogged(p, [row], 'a'));
  expect(pendingFor(a)).toEqual([]);
  expect(pendingFor(b)).toEqual([{ ...draft, pictures: 1, id: replacement }]);
});

test('a matching log row retires only one send and only in the matched history', () => {
  const first = { ...draft, id: 1 };
  const second = { ...draft, id: 2 };
  const p = [first, second];
  const row = { role: 'user', seq: 4, at: 100, text: draft.text };
  expect(retireLogged(p, [row], 'replacement')).toBe(p);
  expect(retireLogged(p, [{ ...row, seq: 3 }], 'a')).toBe(p);
  const remaining = retireLogged(p, [row], 'a');
  expect(remaining).toEqual([{ ...second, after: 4 }]);
  expect(retireLogged(remaining, [row], 'a')).toBe(remaining);
  expect(retireLogged(remaining, [row, { ...row, seq: 5 }], 'a')).toEqual([]);
});

test('each retirement names the send and the log line it became, once', () => {
  const pic = { ...draft, id: 1, pictures: 1, copies: 'k' };
  const row = { role: 'user', seq: 4, at: 101, text: `${draft.text}[Image #1]` };
  const heard: [string | undefined, number][] = [];
  const left = retireLogged([pic], [row], 'a', (p, m) => heard.push([p.copies, m.at]));
  expect(left).toEqual([]);
  retireLogged(left, [row], 'a', (p, m) => heard.push([p.copies, m.at]));
  expect(heard).toEqual([['k', 101]]);
});

test('send now claims only the current turn and pairing until its own reply', () => {
  const chat = target('queue-pane', 'queue-chat');
  const replacement = target('queue-pane', 'queue-chat', 'replacement');
  const first = beginQueuedNow(chat, 'first');
  const second = beginQueuedNow(chat, 'second');
  const otherPairing = beginQueuedNow(replacement, 'first');
  expect(first).not.toBeNull();
  expect(second).not.toBeNull();
  expect(otherPairing).not.toBeNull();
  expect(beginQueuedNow({ ...chat }, 'first')).toBeNull();

  first?.();
  const retry = beginQueuedNow(chat, 'first');
  expect(retry).not.toBeNull();
  first?.();
  expect(beginQueuedNow(chat, 'first')).toBeNull();
  expect(beginQueuedNow(chat, 'second')).toBeNull();
  expect(beginQueuedNow(replacement, 'first')).toBeNull();
  retry?.();
  second?.();
  otherPairing?.();
});

test('a successful queue control marks its remaining messages after a history update', () => {
  const first = { ...draft, id: 1, how: 'queue' } as const;
  const second = { ...first, id: 2, text: '再跑编译' };
  const steered = { ...first, id: 3, text: '检查结果', how: 'steer' } as const;
  const later = { ...second, id: 4, after: 4, at: 101 };
  const settle = queuedNowReceipt([first, second, steered]);
  const logged = { role: 'user', seq: 4, at: 100, text: first.text };
  const remaining = retireLogged([first, second, steered, later], [logged], 'a');
  expect(remaining[0]).not.toBe(second);
  expect(settle(remaining)).toEqual([
    { ...second, after: 4, now: true },
    { ...steered, after: 4 },
    later,
  ]);
});

afterEach(() => {
  jest.restoreAllMocks();
  jest.useRealTimers();
});

function idleClock() {
  jest.useFakeTimers();
  let now = 101_000;
  jest.spyOn(Date, 'now').mockImplementation(() => now);
  return (ms: number) => {
    now += ms;
    jest.advanceTimersByTime(ms);
  };
}

test('an idle pending bubble expires without a history or status change', () => {
  const advance = idleClock();
  let pending: Pending[] = [{ ...draft, id: 1 }];
  schedulePendingExpiry(pending, false, 0, (change) => { pending = change(pending); });
  advance(28_999);
  expect(pending).toHaveLength(1);
  advance(1);
  expect(pending).toEqual([]);
});

test('working keeps pending and stopping starts its idle lifetime at the last work', () => {
  const advance = idleClock();
  let pending: Pending[] = [{ ...draft, id: 1 }];
  const update = (change: (items: Pending[]) => Pending[]) => { pending = change(pending); };
  expect(schedulePendingExpiry(pending, true, 101, update)).toBeUndefined();
  advance(120_000);
  expect(pending).toHaveLength(1);
  schedulePendingExpiry(pending, false, 221, update);
  advance(29_999);
  expect(pending).toHaveLength(1);
  advance(1);
  expect(pending).toEqual([]);
});

test('expiry cleans up a departed scope and keeps a later list with nothing expired', () => {
  const advance = idleClock();
  const before = [{ ...draft, id: 1 }];
  const expireOld = jest.fn();
  schedulePendingExpiry(before, false, 0, expireOld)?.();
  const fresh = [{ ...draft, id: 2, at: 110 }];
  let current: Pending[] = fresh;
  schedulePendingExpiry(before, false, 0, (change) => { current = change(current); });
  advance(29_000);
  expect(expireOld).not.toHaveBeenCalled();
  expect(current).toBe(fresh);
});

test('old pending text is paired once per nearby logged user row, for display only', () => {
  const old = [{ ...draft, id: 1, how: 'queue' as const }, { ...draft, id: 2 }];
  const current = { ...draft, id: 3, generation: 'new' };
  const unknown = { ...draft, id: 4, generation: null };
  const all: Pending[] = [...old, current, unknown];
  const row = { role: 'user', seq: 1, at: 100, text: draft.text };
  expect(pendingDisplayMatches(all, [row], null)).toEqual(new Set());
  expect(pendingDisplayMatches(all, [{ ...row, role: 'agent' }, { ...row, at: 106 }], 'new')).toEqual(new Set());
  expect(pendingDisplayMatches(all, [row], 'new')).toEqual(new Set([1]));
  expect(pendingDisplayMatches(all, [row, { ...row, seq: 2 }], 'new')).toEqual(new Set([1, 2]));
  expect(pendingDisplayMatches([current, unknown], [row], 'new')).toEqual(new Set());
  expect(retireLogged(old, [row], 'new')).toBe(old);
  expect(all[0]).toEqual({ ...draft, id: 1, how: 'queue' });
});
