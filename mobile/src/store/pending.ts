// Messages sent from this phone that the conversation's log does not have yet, kept per
// host, pairing, terminal and conversation. A deep link to another conversation reuses the chat screen, so state held in it
// followed along: Claude's 「已立刻发送」 bubble showed under a Codex conversation (2026-11-18 walk).
import { useSyncExternalStore } from 'react';
import type { How } from '@/ui/busy';
import { sameWords } from '@/ui/sent';
import { type ChatDraftTarget, chatDraftKey } from './chatDraft';

/** `queued`: sent while the Agent worked; what that means depends on the CLI (ui/busy.ts). */
/** `uris`: the pictures as picked, shown while it sends; `copies`: their kept copies' id (sentPictures). */
export type Pending = { id: number; after: number; generation: string | null; text: string; at: number; queued?: boolean; pictures?: number; uris?: string[]; copies?: string; how?: How; now?: boolean };

const NONE: Pending[] = [];
let all = new Map<string, Pending[]>();
const listeners = new Set<() => void>();
let serial = 0;
const sendingQueues = new Map<string, () => void>();

const notify = () => listeners.forEach((listener) => listener());
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
};

const queueKey = (target: ChatDraftTarget, turn: string) =>
  target.session && target.device && turn ? JSON.stringify([chatDraftKey(target), turn]) : null;

/** A send-now request controls one turn. Keep the claim while this chat is off screen. */
export function beginQueuedNow(target: ChatDraftTarget, turn: string) {
  const key = queueKey(target, turn);
  if (!key || sendingQueues.has(key)) return null;
  const finish = () => {
    if (sendingQueues.get(key) !== finish) return;
    sendingQueues.delete(key);
    notify();
  };
  sendingQueues.set(key, finish);
  notify();
  return finish;
}

export function useQueuedNowInFlight(target: ChatDraftTarget, turn: string) {
  const key = queueKey(target, turn);
  return useSyncExternalStore(subscribe, () => !!key && sendingQueues.has(key));
}

/** What the terminal's conversation has on its way. */
export const pendingFor = (target: ChatDraftTarget) =>
  target.session && target.device ? all.get(chatDraftKey(target)) ?? NONE : NONE;

/** Changes one terminal's list; the others stay as they are. */
export function updatePending(target: ChatDraftTarget, change: (p: Pending[]) => Pending[]) {
  if (!target.session || !target.device) return;
  const key = chatDraftKey(target);
  const had = all.get(key) ?? NONE;
  const next = change(had);
  if (next === had || (!next.length && !had.length)) return;
  all = new Map(all);
  if (next.length) all.set(key, next);
  else all.delete(key);
  notify();
}

export function addPending(target: ChatDraftTarget, entry: Omit<Pending, 'id'>) {
  const id = ++serial;
  updatePending(target, (current) => [...current, { id, ...entry }]);
  return id;
}

// History updates may change a bubble's cursor while the control reply is on its way.
export function queuedNowReceipt(pending: Pending[]) {
  const ids = new Set(pending.filter((p) => p.how === 'queue' && !p.now).map((p) => p.id));
  return (current: Pending[]) => current.map((p) => ids.has(p.id) && !p.now ? { ...p, now: true } : p);
}

type Logged = { seq: number; at: number; text: string; role: string };

/**
 * One new logged message can retire only one pending bubble, even on subsequent renders.
 * `retired` hears each pairing: the one moment a log line is known to be this send.
 */
export function retireLogged(pending: Pending[], messages: Logged[], generation: string | null, retired?: (p: Pending, m: Logged) => void): Pending[] {
  if (!generation || !pending.length) return pending;
  let rest = pending;
  for (const m of messages) {
    if (m.role !== 'user') continue;
    const i = rest.findIndex((p) => p.generation === generation && m.seq > p.after
      && m.at >= p.at - 5 && sameWords(m.text, p.text, p.pictures));
    if (i < 0) continue;
    retired?.(rest[i], m);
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

export const usePending = (target: ChatDraftTarget) =>
  useSyncExternalStore(subscribe, () => pendingFor(target));
