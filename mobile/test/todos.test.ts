// The 待办 tab reads todos as the computer sends them, old computers' four fields included.
import { describe, expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import type { Card, Machine, Todo } from '../src/remote/hub';
import { tapSpace } from '../src/ui/inbox';
import { dueTone, lastNote, shelveTodos, todoTone, touched, waitingTarget } from '../src/ui/todos';

const todo = (id: string, space: string, more: Partial<Todo> = {}): Todo => ({ id, space, title: id, agent: 'claude', ...more });
const machine = (todos: Todo[], cards: Partial<Card>[] = [], id = 'm') =>
  ({ id, status: 'online', cards: cards as Card[], spaces: { a: 'alpha', b: 'beta' }, todos }) as unknown as Machine;
const ids = (s: ReturnType<typeof shelveTodos>) => s.groups.map((g) => [g.space, g.items.map((i) => i.todo.id)]);

describe('the 待办 tab', () => {
  test('groups by space name, yours to judge first, then worked on, then not started, newest moved first', () => {
    const s = shelveTodos(
      [
        machine([
          todo('idle-old', 'a', { state: 'not_started', created: 1 }),
          todo('idle-new', 'a', { state: 'not_started', created: 5 }),
          todo('working', 'a', { state: 'working', created: 2 }),
          todo('judge', 'a', { state: 'settled', created: 0 }),
          todo('claim', 'a', { state: 'claimed', created: 0 }),
          todo('other', 'b', { state: 'working' }),
        ]),
      ],
      null,
    );
    expect(ids(s)).toEqual([
      ['alpha', ['claim', 'judge', 'working', 'idle-new', 'idle-old']],
      ['beta', ['other']],
    ]);
    expect(s.total).toBe(6);
    expect(s.chips.map((c) => [c.space, c.count])).toEqual([
      [null, 6],
      ['alpha', 5],
      ['beta', 1],
    ]);
  });
  test('overdue first, longest first, then due today, before every state; a day to come moves nothing', () => {
    const s = shelveTodos([machine([
      todo('claim', 'a', { state: 'claimed' }),
      todo('later', 'a', { state: 'not_started', due: '2030-01-01', due_label: '01-01 到期' }),
      todo('today', 'a', { state: 'not_started', due: '2026-12-24', due_today: true }),
      todo('late', 'a', { state: 'noted', due: '2026-12-20', overdue: true }),
      todo('later-late', 'a', { state: 'working', due: '2026-12-22', overdue: true }),
    ])], null);
    expect(ids(s)).toEqual([['alpha', ['late', 'later-late', 'today', 'claim', 'later']]]);
    expect(s.groups[0].items.map((i) => dueTone(i.todo))).toEqual(['err', 'err', 'wait', 'dim', 'dim']);
  });
  test('its count goes to the conversation that waits, or to the todo when that is no longer so', () => {
    const asks = todo('x', 'a', { waiting: 1, terminal: 't' });
    const at = (needs_you: boolean, id = 't') => machine([asks], [{ id, needs_you }]);
    expect(waitingTarget(at(true), asks.id)).toEqual({ terminal: 't' });
    expect(waitingTarget(at(false), asks.id)).toBeUndefined();
    expect(waitingTarget(at(true, 'other'), asks.id)).toBeUndefined();
    expect(waitingTarget({ ...at(true), todos: [{ ...asks, waiting: 0 }] }, asks.id)).toBeUndefined();
    expect(waitingTarget(undefined, asks.id)).toBeUndefined();
  });
  test('a background question takes the count to its session only while it still asks', () => {
    const asks = todo('x', 'a', { waiting: 1, session: 'bg' });
    const m = machine([asks], [{ id: 'running', needs_you: false }]);
    m.others = [{ kind: 'background', session: 'bg', needs_you: true }] as Machine['others'];
    expect(waitingTarget(m, asks.id)).toEqual({ session: 'bg' });
    expect(waitingTarget({ ...m, status: 'offline' }, asks.id)).toBeUndefined();
    expect(waitingTarget({ ...m, todos: [] }, asks.id)).toBeUndefined();
    m.others![0].needs_you = false;
    expect(waitingTarget(m, asks.id)).toBeUndefined();
  });
  test('a chip shows one space; a space that has gone reads as all; one space has no chips', () => {
    const m = machine([todo('x', 'a'), todo('y', 'b')]);
    expect(ids(shelveTodos([m], 'beta'))).toEqual([['beta', ['y']]]);
    expect(shelveTodos([m], 'gone').filter).toBeNull();
    expect(shelveTodos([machine([todo('x', 'a')])], null).chips).toEqual([]);
  });
  test('a second tap on the space shown brings every space back, as on the home screen', () => {
    const m = machine([todo('x', 'a'), todo('y', 'b')]);
    const beta = shelveTodos([m], tapSpace('beta', null));
    expect(beta.filter).toBe('beta');
    expect(tapSpace('alpha', beta.filter)).toBe('alpha');
    expect(shelveTodos([m], tapSpace('beta', beta.filter)).groups).toHaveLength(2);
    // The page draws its own chips, bigger than the home screen's, with the same rule.
    expect(readFileSync(new URL('../src/app/todos.tsx', import.meta.url), 'utf8')).toContain('setSpace(tapSpace(c.space, shelf.filter))');
  });
  test('All stays reachable when another space loses its last todo but still has a stale conversation', () => {
    const a = todo('x', 'a');
    const cards = [{ id: 'old', agent: 'claude', column: 'stale', space: 'b', cwd: '/y' }];
    const selected = shelveTodos([machine([a, todo('y', 'b')], cards)], 'alpha');
    const m = machine([a], cards);
    const s = shelveTodos([m], selected.filter);
    expect(s.filter).toBe('alpha');
    expect(s.stale).toEqual([]);
    expect(s.chips).toEqual([{ space: null, count: 1 }, { space: 'alpha', count: 1 }]);
    const all = shelveTodos([m], s.chips[0].space);
    expect(all.stale.map((i) => i.c.id)).toEqual(['old']);
    expect(all.chips).toEqual([]);
  });
  test('one remaining todo space needs no chips when the filter hides nothing', () => {
    const m = machine([todo('x', 'a')], [
      { id: 'a-old', agent: 'claude', column: 'stale', space: 'a', cwd: '/x' },
      { id: 'running', agent: 'claude', column: 'running', space: 'b', cwd: '/y' },
      { id: 'shell', agent: null, column: 'stale', space: 'b', cwd: '/y' },
    ]);
    expect(shelveTodos([m], 'alpha').chips).toEqual([]);
  });
  test('an old computer sends four fields: listed as not started, nothing more', () => {
    const t = todo('old', 'a');
    expect(todoTone(t)).toBe('dim');
    expect(lastNote(t)).toBe('');
    expect(touched(t)).toBe(0);
    expect(ids(shelveTodos([machine([t])], null))).toEqual([['alpha', ['old']]]);
  });
  test('progress: the newest note, its first line, moves it', () => {
    const t = todo('n', 'a', { created: 1, notes: [{ at: 3, text: 'first' }, { at: 9, text: 'PR open\nwaiting on CI' }] });
    expect(lastNote(t)).toBe('PR open');
    expect(touched(t)).toBe(9);
  });
  test('stale conversations come from the computer’s column, in the space shown', () => {
    const m = machine([], [
      { id: 'old', agent: 'claude', column: 'stale', space: 'a', cwd: '/x', updated: 1 },
      { id: 'run', agent: 'claude', column: 'running', space: 'a', cwd: '/x' },
      { id: 'shell', agent: null, column: 'stale', space: 'a', cwd: '/x' },
      { id: 'b-old', agent: 'codex', column: 'stale', space: 'b', cwd: '/y', updated: 2 },
    ]);
    expect(shelveTodos([m], null).stale.map((i) => i.c.id)).toEqual(['b-old', 'old']);
    expect(shelveTodos([m, machine([todo('t', 'a')], [], 'n')], 'alpha').stale.map((i) => i.c.id)).toEqual(['old']);
  });
});
