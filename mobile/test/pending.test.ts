import { expect, test } from 'bun:test';
import { addPending, pendingFor, retireLogged, updatePending } from '../src/store/pending';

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
