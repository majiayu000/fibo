// The 待办 tab: every todo you have not closed, by space, and the conversations nobody has
// touched for days. What runs now is the home screen's; this is what you wrote down to do.
// Pure, so tests run it without React Native.
import type { Card, Machine, Other, Todo } from '../remote/types';
import { type Shown, otherCard } from './others';
import { spaceName } from './status';

export type TodoItem = { m: Machine; todo: Todo };

export const todoKey = ({ m, todo }: TodoItem) => `${m.id}/${todo.id}`;

/** The space a todo is listed under, by the name you see, as conversations are. */
export const todoSpace = (m: Machine, t: Todo) => m.spaces[t.space] || t.space;

/** When it last moved: its newest progress, else when you noted it. */
export const touched = (t: Todo) => t.notes?.at(-1)?.at ?? t.created ?? 0;

/** Waiting on you to judge first, then what is being worked on, then what nobody started. */
const ORDER: Record<string, number> = { claimed: 0, proven: 1, settled: 2, working: 3, noted: 4, not_started: 5, idle: 6, deferred: 7 };
const order = (t: Todo) => ORDER[t.state ?? ''] ?? ORDER.not_started;

/** Past its day, then on it, as the computer's calendar has it; the rest keep their order. */
const urgency = (t: Todo) => (t.overdue ? 0 : t.due_today ? 1 : 2);
function byUrgency(a: Todo, b: Todo) {
  const u = urgency(a);
  // The longest overdue first; `YYYY-MM-DD` sorts as it reads.
  return u - urgency(b) || (u < 2 ? (a.due ?? '').localeCompare(b.due ?? '') : 0);
}

/** How its due day is coloured. */
export const dueTone = (t: Todo): 'err' | 'wait' | 'dim' => (t.overdue ? 'err' : t.due_today ? 'wait' : 'dim');

/** The conversation a todo's count goes to: only one that needs you now, else none, and the
 *  todo itself opens. The one it names may have been answered, or only work on it. */
export function waitingTarget(m: Machine | undefined, id: string): { terminal: string } | { session: string } | undefined {
  if (m?.status !== 'online') return;
  const t = m.todos?.find((todo) => todo.id === id);
  if (!t?.waiting) return;
  if (t.terminal && m.cards.some((c) => c.id === t.terminal && c.needs_you)) return { terminal: t.terminal };
  if (t.session && m.others?.some((o) => o.session === t.session && o.kind === 'background' && o.needs_you)) return { session: t.session };
}

/** How a state's words are coloured: yours to judge, being worked on, or quiet. */
export function todoTone(t: Todo): 'ok' | 'run' | 'dim' {
  if (t.state === 'claimed' || t.state === 'proven' || t.state === 'settled') return 'ok';
  if (t.state === 'working') return 'run';
  return 'dim';
}

export type TodoChip = { space: string | null; count: number };

/** Live terminal cards declare their column. History has no terminal and carries the host's status. */
export const isStale = (c: Card | Other) => !!c.agent && ('kind' in c ? c.status === 'stale' : c.column === 'stale');

export type TodoShelf = {
  /** The space shown, null for all; a saved one that has gone reads as all. */
  filter: string | null;
  /** By name. Keep All available while the filter hides stale conversations. */
  chips: TodoChip[];
  /** By space name; due first in each, then newest-moved first within its order. */
  groups: { space: string; items: TodoItem[] }[];
  total: number;
  /** Conversations untouched past the computer's stale days, in the space shown. */
  stale: { m: Machine; c: Shown }[];
};

export function shelveTodos(machines: Machine[], selected: string | null): TodoShelf {
  const all: TodoItem[] = machines.flatMap((m) => (m.todos ?? []).map((todo) => ({ m, todo })));
  const name = (i: TodoItem) => todoSpace(i.m, i.todo);
  const names = [...new Set(all.map(name))].sort((a, b) => a.localeCompare(b));
  const filter = selected !== null && names.includes(selected) ? selected : null;
  const shown = all
    .filter((i) => filter === null || name(i) === filter)
    .sort((a, b) => byUrgency(a.todo, b.todo) || order(a.todo) - order(b.todo) || touched(b.todo) - touched(a.todo));
  const groups = new Map<string, TodoItem[]>();
  for (const i of shown) groups.set(name(i), [...(groups.get(name(i)) ?? []), i]);
  const allStale = machines.flatMap((m) => [...m.cards.filter(isStale), ...(m.others ?? []).filter(isStale).map(otherCard)].map((c) => ({ m, c })));
  const stale = allStale
    .filter((i) => filter === null || spaceName(i.m, i.c) === filter)
    .sort((a, b) => (b.c.updated ?? 0) - (a.c.updated ?? 0));
  // The last todo in another space can close while its stale conversations are still filtered out.
  const chips = names.length > 1 || stale.length < allStale.length
    ? [{ space: null, count: all.length }, ...names.map((n) => ({ space: n, count: all.filter((i) => name(i) === n).length }))]
    : [];
  return { filter, chips, groups: [...groups].map(([n, items]) => ({ space: n, items })), total: all.length, stale };
}

/** The line under a todo's title: its newest progress, one line of it. */
export const lastNote = (t: Todo) => t.notes?.at(-1)?.text.split('\n')[0] ?? '';
