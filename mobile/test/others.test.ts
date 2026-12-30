// Conversations with no running terminal: where the home screen puts them, that search finds
// them, how they arrive, and that a computer too old to send them changes nothing.
import { expect, test } from 'bun:test';
import { patchOthers } from '../src/remote/cards';
import type { Remote } from '../src/remote/client';
import { readSnapshot } from '../src/remote/snapshot';
import type { Card, Machine, Other } from '../src/remote/types';
import { buildHomeRows } from '../src/ui/homeRows';
import { arrange, asksElsewhere, asksElsewhereLine, pulse, searchCards, searchScope, shelve } from '../src/ui/inbox';
import { shelveTodos } from '../src/ui/todos';
import { chatParams, otherCard } from '../src/ui/others';
import { rowDetail, stateLine, statusWord } from '../src/ui/status';

const other = (session: string, over: Partial<Other> = {}): Other => ({
  session, kind: 'ended', title: `Task ${session}`, agent: 'claude', agent_name: 'Claude Code', space: 's', cwd: '/repo/a',
  phase: 'idle', status: 'review', status_label: '等你验收', detail: 'Agent 已退出', updated: 10, resumable: true,
  turn: 't', outcome: 'open', outcome_seen: 'Open', outcome_version: 'v', ...over,
});
const asks = other('bg', { kind: 'background', phase: 'waiting', status: 'waiting', status_label: '等你回答', needs_you: true, detail: '用哪个分支？' });
const machine = (over: Partial<Machine>) => ({ id: 'm', name: 'Mac', status: 'online', ops: ['outcome'], cards: [], spaces: { s: 'fibo' }, link: { device: 'd' }, ...over }) as unknown as Machine;
const layout = (m: Machine, over: object = {}) =>
  buildHomeRows({ loaded: true, machines: [m], shelf: shelve(arrange([m], []), null), unsent: [], reviewOpen: true, runningOpen: true, allRunning: false, laterOpen: false, doneOpen: false, ...over }).rows;

test('one in the background that asks you is pinned, named and counted like any other', () => {
  const m = machine({ others: [asks] });
  const shelf = shelve(arrange([m], []), null);
  expect(shelf.pinned.map((i) => i.c.session)).toEqual(['bg']);
  expect([shelf.acts, shelf.waiting]).toEqual([1, 1]);
  expect(pulse(shelf)).toEqual({ text: '1 个等你回答', urgent: true });
  expect(layout(m).map((r) => r.kind)).toEqual(['pinned', 'quiet']);
  // From another conversation too, and never from its own page.
  expect(asksElsewhereLine(asksElsewhere([m], 'm', 'pty'))?.text).toContain('Task bg');
  expect(asksElsewhere([m], 'm', '', 'bg')).toEqual([]);
});

test('ended ones and ones in another program fold apart, with counts, and count for nothing', () => {
  const m = machine({
    othersMore: 3,
    others: [
      other('a', { updated: 1 }),
      // Its question died with it: nobody is asked.
      other('b', { updated: 2, phase: 'waiting', status: 'waiting', status_label: '等你回答' }),
      other('x', { kind: 'external', phase: 'working', status: 'running', status_label: '在跑', outcome: null, outcome_seen: undefined, outcome_version: null }),
      other('run', { kind: 'background', phase: 'working', status: 'running', status_label: '在跑', detail: '运行 cargo test' }),
      other('d', { outcome: 'done' }),
    ],
  });
  const shelf = shelve(arrange([m], []), null);
  expect(pulse(shelf).text).toBe('1 个在跑');
  expect(shelf.waiting).toBe(0);
  const folded = layout(m).map((r) => (r.kind === 'group' ? `${r.group} ${r.count}` : r.key));
  expect(folded).toEqual(['running 1', 'm/session:run', 'done 1', 'ended 2', 'external 1', 'quiet']);
  const open = layout(m, { endedOpen: true, externalOpen: true });
  expect(open.map((r) => r.key).slice(3)).toEqual(['g-ended', 'm/session:b', 'm/session:a', 'more-ended', 'g-external', 'm/session:x', 'quiet']);
  expect(open.find((r) => r.kind === 'more-ended')).toMatchObject({ count: 3 });
});

test('the count left on the computer is visible even without an ended group', () => {
  const m = machine({ othersMore: 2, others: [asks] });
  expect(layout(m).find((r) => r.kind === 'more-ended')).toMatchObject({ count: 2 });
  const filtered = { ...shelve(arrange([m], []), null), filter: 'fibo' };
  expect(layout(m, { shelf: filtered }).some((r) => r.kind === 'more-ended')).toBe(false);
});

test('an ended one says how it ended beside its state, not instead of it', () => {
  const c = otherCard(other('e', { status: 'error', status_label: '出错了', detail: 'Agent 已退出 · 额度用完' }));
  expect([stateLine(c), rowDetail(c)]).toEqual(['出错了', 'Agent 已退出 · 额度用完']);
});

test('search finds them, and each opens by its session', () => {
  const a = arrange([machine({ others: [asks, other('old', { title: '修登录' })] })], []);
  const [found] = searchCards(a, '修登录', null);
  expect(chatParams('m', found.c)).toEqual({ machine: 'm', session: 'old' });
  expect(chatParams('m', { id: 'pty', session: 's1' } as Card)).toEqual({ machine: 'm', terminal: 'pty', session: 's1' });
  expect(chatParams('m', { id: 'pty', session: null } as Card)).toEqual({ machine: 'm', terminal: 'pty' });
});

test('an Agent that did not come up keeps a row with its words; the count of what needs you is the computer’s', () => {
  const card = (id: string, state: string, prompt?: string) =>
    ({ id, space: 's', tab: '', cwd: '/x', phase: 'shell', status: 'shell', launch: { state, agent: 'claude', agent_name: 'Claude Code', label: '没启动起来', line: 'l', prompt } }) as unknown as Card;
  const m = machine({ cards: [card('f', 'failed', '修登录\n第二行'), card('quit', 'exited'), card('kept', 'exited', '写测试'), { id: 'sh', phase: 'shell', cwd: '/x', space: 's', tab: '' }] });
  const shelf = shelve(arrange([m], []), null);
  expect(shelf.ahead.map((i) => i.c.id)).toEqual(['f']);
  expect(chatParams(m.id, shelf.ahead[0].c)).toEqual({ machine: 'm', terminal: 'f' });
  expect(shelf.behind.map((i) => i.c.id)).toEqual(['kept']);
  expect([shelf.acts, shelf.waiting, pulse(shelf).urgent]).toEqual([0, 0, false]);
  expect([statusWord(shelf.ahead[0].c), rowDetail(shelf.ahead[0].c)]).toEqual(['没启动起来', '修登录']);
});

test('they come, change and go by session', () => {
  const [a, b] = [other('a'), other('b')];
  const have = [a, b];
  expect(patchOthers(have, {})).toBe(have);
  const b2 = other('b', { detail: 'x' });
  expect(patchOthers(have, { others_changed: [b2] })).toEqual([a, b2]);
  expect(patchOthers(have, { others_order: ['b'] })).toEqual([b]);
  expect(patchOthers(have, { others_order: ['c'] })).toBeNull();
});

const answering = (reply: unknown) => ({ request: async () => reply }) as unknown as Remote;

test('a computer that sends none leaves none, whichever way it lists', async () => {
  const viaList = await readSnapshot(answering({ terminals: [] }), ['list'], 'Mac');
  expect(viaList?.fields.others).toEqual([]);
  const viaCards = await readSnapshot(answering({ rev: 1, order: [] }), ['cards'], 'Mac');
  expect(viaCards?.fields.others).toEqual([]);
});

test('one it cannot place asks for the whole list again', async () => {
  const read = await readSnapshot(answering({ rev: 3, others_order: ['new'] }), ['cards'], 'Mac', { rev: 2, cards: [], others: [] });
  expect(read).toBeNull();
  const next = await readSnapshot(answering({ rev: 3, others_order: ['a'], others_changed: [other('a')], others_more: 2 }), ['cards'], 'Mac', { rev: 2, cards: [], others: [] });
  expect(next?.fields).toMatchObject({ others: [{ session: 'a' }], othersMore: 2 });
});

test('due_background_is_visible once after a patch and a fresh snapshot', () => {
  const review = other('work', { kind: 'background', needs_you: true, detail: '' });
  const before: Other = { ...review, needs_you: false, status: 'deferred', outcome: 'deferred' };
  const due = { ...review, reminder_due: true };
  const shelf = (others: Other[]) => shelve(arrange([machine({ others })], []), null);
  expect(shelf([before]).later).toHaveLength(1);
  for (const rows of [patchOthers([before], { others_changed: [due] })!, [due]]) {
    const s = shelf(rows);
    expect(s.ahead.map(i => i.c.session)).toEqual(['work']);
    expect([s.review.length, s.later.length, s.waiting]).toEqual([0, 0, 1]);
  }
  expect(shelf([review]).review).toHaveLength(1);
});

test('stale_history_on_phone opens the ended session, not a synthetic terminal', () => {
  const stale = other('old', { status: 'stale', status_label: '很久没动' });
  const m = machine({ others: [stale, other('recent')] });
  const shelf = shelveTodos([m], null);
  expect(shelf.stale.map(i => i.c.session)).toEqual(['old']);
  expect(chatParams(m.id, shelf.stale[0].c)).toEqual({ machine: 'm', session: 'old' });
  expect(shelveTodos([machine({ others: [other('old')] })], null).stale).toEqual([]);
});

test('search_retains_history_scope when the last live session in a space ends', () => {
  const m = machine({
    spaces: { s: 'A', b: 'B', c: 'C' },
    others: [asks, other('history', { space: 'b' }), other('outside', { kind: 'external', space: 'c' })],
  });
  const a = arrange([m], []);
  const { filter, chips } = searchScope(a, 'B');
  expect(chips.map(c => [c.name, c.count])).toEqual([[null, 3], ['A', 1], ['B', 1], ['C', 1]]);
  expect(searchCards(a, 'Task', filter).map(i => i.c.session)).toEqual(['history']);
  const empty = arrange([machine({ others: [asks] })], []);
  expect(searchScope(empty, 'B').filter).toBe('B');
  expect(searchCards(empty, 'Task', searchScope(empty, 'B').filter)).toEqual([]);
});
