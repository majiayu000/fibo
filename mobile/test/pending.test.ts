import { afterEach, expect, jest, test } from 'bun:test';
import { addPending, pendingDisplayMatches, pendingFor, retireLogged, schedulePendingExpiry, updatePending, type Pending } from '../src/store/pending';

const draft = { text: '先看测试', at: 100, after: 3, generation: 'a' } as const;

test('a bubble stays in its own conversation when the same terminal is reused', () => {
  const first = addPending('mac', 't', 's1', { ...draft, how: 'queue' });
  updatePending('mac', 't', 's1', (p) => p.map((x) => (x.how === 'queue' ? { ...x, now: true } : x)));
  expect(pendingFor('other-mac', 't', 's1')).toEqual([]);
  expect(pendingFor('mac', 't', 's2')).toEqual([]);
  const second = addPending('mac', 't', 's2', draft);
  const third = addPending('mac', 't', 's2', draft);
  updatePending('mac', 't', 's2', (p) => p.filter((x) => x.id !== second));
  expect(pendingFor('mac', 't', 's1')).toEqual([{ ...draft, id: first, how: 'queue', now: true }]);
  expect(pendingFor('mac', 't', 's2')).toEqual([{ ...draft, id: third }]);
});

test('an unchanged list keeps its identity, so the screen does not redraw', () => {
  const before = pendingFor('mac', 'quiet', 's');
  updatePending('mac', 'quiet', 's', (p) => p.filter(() => true));
  expect(pendingFor('mac', 'quiet', 's')).toBe(before);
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
