// Messages sent from this phone that the conversation's log does not have yet, kept per
// host, terminal and conversation. A deep link to another conversation reuses the chat screen, so state held in it
// followed along: Claude's 「已立刻发送」 bubble showed under a Codex conversation (2026-11-18 walk).
import { useSyncExternalStore } from 'react';
import type { How } from '@/ui/busy';
import { sameWords } from '@/ui/sent';

/** `queued`: sent while the Agent worked; what that means depends on the CLI (ui/busy.ts). */
export type Pending = { id: number; after: number; generation: string | null; text: string; at: number; queued?: boolean; pictures?: number; how?: How; now?: boolean };

const NONE: Pending[] = [];
let all = new Map<string, Pending[]>();
const listeners = new Set<() => void>();
const keyOf = (machine: string, terminal: string, session: string) => JSON.stringify([machine, terminal, session]);
let serial = 0;

/** What the terminal's conversation has on its way. */
export const pendingFor = (machine: string, terminal: string, session: string | null) =>
  session ? all.get(keyOf(machine, terminal, session)) ?? NONE : NONE;

/** Changes one terminal's list; the others stay as they are. */
export function updatePending(machine: string, terminal: string, session: string | null, change: (p: Pending[]) => Pending[]) {
  if (!session) return;
  const key = keyOf(machine, terminal, session);
  const had = all.get(key) ?? NONE;
  const next = change(had);
  if (next === had || (!next.length && !had.length)) return;
  all = new Map(all);
  if (next.length) all.set(key, next);
  else all.delete(key);
  listeners.forEach((l) => l());
}

export function addPending(machine: string, terminal: string, session: string, entry: Omit<Pending, 'id'>) {
  const id = ++serial;
  updatePending(machine, terminal, session, (current) => [...current, { id, ...entry }]);
  return id;
}

type Logged = { seq: number; at: number; text: string; role: string };

/** One new logged message can retire only one pending bubble, even on subsequent renders. */
export function retireLogged(pending: Pending[], messages: Logged[], generation: string | null): Pending[] {
  if (!generation || !pending.length) return pending;
  let rest = pending;
  for (const m of messages) {
    if (m.role !== 'user') continue;
    const i = rest.findIndex((p) => p.generation === generation && m.seq > p.after
      && m.at >= p.at - 5 && sameWords(m.text, p.text, p.pictures));
    if (i < 0) continue;
    rest = rest.filter((_, j) => j !== i)
      .map((p) => p.generation === generation && p.after < m.seq ? { ...p, after: m.seq } : p);
    if (!rest.length) break;
  }
  return rest;
}

/** A quiet chat still wakes at its oldest pending deadline. */
export function schedulePendingExpiry(
  pending: Pending[], working: boolean, lastWork: number,
  update: (change: (items: Pending[]) => Pending[]) => void,
) {
  if (working || !pending.length) return;
  const expires = (p: Pending) => Math.max(p.at, lastWork) * 1000 + 30_000;
  const next = Math.min(...pending.map(expires));
  const timer = setTimeout(() => {
    const now = Date.now();
    update((items) => {
      const kept = items.filter((p) => now < expires(p));
      return kept.length === items.length ? items : kept;
    });
  }, Math.max(0, Math.ceil(next - Date.now())));
  return () => clearTimeout(timer);
}

/** An old cursor cannot establish delivery. A similar real row can only replace the bubble's words. */
export function pendingDisplayMatches(pending: Pending[], messages: Logged[], generation: string | null): Set<number> {
  const matched = new Set<number>();
  if (!generation) return matched;
  const previous = pending.filter((p) => p.generation && p.generation !== generation);
  if (!previous.length) return matched;

  for (const m of messages) {
    if (m.role !== 'user') continue;
    const p = previous.find((p) => !matched.has(p.id) && Math.abs(m.at - p.at) <= 5
      && sameWords(m.text, p.text, p.pictures));
    if (p) matched.add(p.id);
    if (matched.size === previous.length) break;
  }
  return matched;
}

export const usePending = (machine: string, terminal: string, session: string | null) =>
  useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => pendingFor(machine, terminal, session),
  );
