// Snapshot reading and normalization for `list` and `cards` replies, preserving existing
// references for unchanged spaces, quiet spaces, todos and agent names.
import type { Space } from '../ui/spaces';
import { type CardsReply, type OthersReply, patch, patchOthers } from './cards';
import type { Remote } from './client';
import { deepEqual } from './equal';
import type { Card, ListedSpace, ListPayload, ListReply, Machine, Other } from './types';

export type Snapshot = { fields: Partial<Machine>; rev?: number };
export type ListedCurrent = Pick<Machine, 'spaces' | 'spaceDirs' | 'spaceList' | 'quietSpaces' | 'todos' | 'agentNames' | 'warnings'>;

function sameSpaces(prev: Space[] | undefined, next: ListedSpace[]): boolean {
  if (!prev || prev.length !== next.length) return false;
  for (let i = 0; i < next.length; i++) {
    const a = prev[i];
    const b = next[i];
    if (a.id !== String(b.id) || a.name !== String(b.name ?? '') || a.cwd !== String(b.cwd ?? '') || a.waiting !== (b.waiting ?? undefined)) return false;
  }
  return true;
}

function toSpaces(list: ListedSpace[]): Space[] {
  return list.map((s) => ({
    id: String(s.id), name: String(s.name ?? ''), cwd: String(s.cwd ?? ''), ...(s.waiting != null && { waiting: s.waiting }),
  }));
}

/** What `spaces` says, as a machine keeps it; reuses existing references when unchanged. */
export function listed(list: ListPayload, name: string, current?: ListedCurrent): Partial<Machine> {
  const out: Partial<Machine> = {
    name: list.machine?.name || name,
  };
  if (list.spaces) {
    if (current?.spaceList && current.spaces && current.spaceDirs && sameSpaces(current.spaceList, list.spaces)) {
      out.spaces = current.spaces;
      out.spaceDirs = current.spaceDirs;
      out.spaceList = current.spaceList;
    } else {
      const spaceList = toSpaces(list.spaces);
      out.spaces = Object.fromEntries(spaceList.map((s) => [s.id, s.name]));
      out.spaceDirs = Object.fromEntries(spaceList.filter((s) => s.cwd).map((s) => [s.cwd, s.name]));
      out.spaceList = spaceList;
    }
  }
  if (Array.isArray(list.quiet)) {
    out.quietSpaces = sameSpaces(current?.quietSpaces, list.quiet) ? current!.quietSpaces : toSpaces(list.quiet);
  }
  if (list.todos) {
    out.todos = current?.todos && deepEqual(current.todos, list.todos) ? current.todos : list.todos;
  }
  if (typeof list.others_more === 'number') out.othersMore = list.others_more;
  if (Array.isArray(list.warnings)) {
    out.warnings = current?.warnings && deepEqual(current.warnings, list.warnings) ? current.warnings : list.warnings;
  }
  if (list.machine) {
    const nextAgents = list.machine.agent_names ?? {};
    out.agentNames = current?.agentNames && deepEqual(current.agentNames, nextAgents) ? current.agentNames : nextAgents;
  }
  return out;
}

/** Reads and validates without publishing: every candidate may do this before it wins. */
export async function readSnapshot(
  r: Remote,
  ops: string[],
  name: string,
  previous?: { rev: number; cards: Card[]; others?: Other[] },
  current?: ListedCurrent,
): Promise<Snapshot | null> {
  if (!ops.includes('cards')) {
    const list = await r.request<ListReply>('list');
    if (!Array.isArray(list.terminals)) throw new Error('invalid list response');
    return {
      fields: {
        cards: list.terminals,
        others: list.others ?? [],
        ...listed({ ...list, spaces: list.spaces ?? [], todos: list.todos ?? [], warnings: list.warnings ?? [], others_more: list.others_more ?? 0 }, name, current),
      },
    };
  }
  const reply = await r.request<CardsReply<Card> & OthersReply<Other> & ListPayload>('cards', previous ? { since: previous.rev } : {});
  if (!Number.isSafeInteger(reply.rev) || reply.rev < 1 || (!previous && !Array.isArray(reply.order))) {
    throw new Error('invalid cards response');
  }
  const cards = patch(previous?.cards ?? [], reply);
  // From nothing on a whole reply: a host that sends none has none to show.
  const others = patchOthers(previous?.others ?? [], reply);
  if (!cards || !others) {
    if (!previous) throw new Error('invalid full cards response');
    return null;
  }
  // A whole reply without these is from a host that has none to say: one it replaced may have.
  const all = previous ? reply : { ...reply, warnings: reply.warnings ?? [], others_more: reply.others_more ?? 0 };
  return { rev: reply.rev, fields: { cards, others, ...listed(all, name, current) } };
}
