// Messages sent from this phone that the conversation's log does not have yet, kept per
// host, pairing, terminal and conversation. A deep link to another conversation reuses the chat screen, so state held in it
// followed along: Claude's 「已立刻发送」 bubble showed under a Codex conversation (2026-11-18 walk).
import { useSyncExternalStore } from 'react';
import type { How } from '@/ui/busy';
import { sameWords } from '@/ui/sent';
import { type ChatDraftTarget, chatDraftKey } from './chatDraft';

/** `queued`: sent while the Agent worked; what that means depends on the CLI (ui/busy.ts). */
/** `uris`: the pictures as picked, shown while it sends; `copies`: their kept copies' id (sentPictures). */
/** `delivered`: `send` write succeeded on the host; `sentTurn`: turn stamp captured at send time. */
export type Pending = {
  id: number;
  after: number;
  generation: string | null;
  text: string;
  at: number;
  queued?: boolean;
  pictures?: number;
  uris?: string[];
  copies?: string;
  how?: How;
  now?: boolean;
  delivered?: boolean;
  sentTurn?: string;
};

export type PendingBubble =
  | { kind: 'queued-tap' }
  | { kind: 'delivered' }
  | { kind: 'pending'; reason: 'sent-now' | 'how' | 'busy' | 'sending' };

/** A bubble exists before its pictures finish uploading and can outlive the turn it was sent in. */
export const queuedForNow = (p: Pending, turn: string) =>
  p.how === 'queue' && !!p.delivered && p.sentTurn === turn && !p.now;

/**
 * Decides how a pending bubble renders while waiting for its matching log line.
 * An idle send whose `send` write already succeeded (`p.delivered`) stops showing 「发送中…」
 * once the Agent is running, waiting on approval/answer, or on a newer turn (2026-11-26 L80),
 * while keeping in-flight sends, queued/steered messages, and cross-generation rows distinct.
 */
export function pendingBubbleState(
  p: Pending,
  ctx: { awaitingLog: boolean; running: boolean; waiting: boolean; currentTurn: string; canSendNow: boolean },
): PendingBubble {
  if (p.how === 'queue' && !p.delivered) return { kind: 'pending', reason: 'sending' };
  if (ctx.canSendNow && queuedForNow(p, ctx.currentTurn)) return { kind: 'queued-tap' };
  if (p.now) return { kind: 'pending', reason: 'sent-now' };
  if (p.how) return { kind: 'pending', reason: 'how' };
  if (p.queued) return { kind: 'pending', reason: 'busy' };
  const turnMoved = p.sentTurn !== undefined && !!ctx.currentTurn && ctx.currentTurn !== p.sentTurn;
  if (!ctx.awaitingLog && p.delivered && (ctx.waiting || ctx.running || turnMoved)) {
    return { kind: 'delivered' };
  }
  return { kind: 'pending', reason: 'sending' };
}

/** Age limit for pending entries that have no open chat. */
export const PENDING_STALE_MS = 10 * 60_000;

const NONE: Pending[] = [];
let all = new Map<string, Pending[]>();
const addedAt = new Map<number, number>();
const openChats = new Map<string, number>();
let sweepTimer: ReturnType<typeof setTimeout> | undefined;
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

function keyMachine(draftKey: string): string | null {
  try {
    const parsed: unknown = JSON.parse(draftKey);
    return Array.isArray(parsed) && typeof parsed[0] === 'string' ? parsed[0] : null;
  } catch {
    return null;
  }
}

function scheduleSweep() {
  if (sweepTimer !== undefined) {
    clearTimeout(sweepTimer);
    sweepTimer = undefined;
  }
  let earliest = Infinity;
  for (const [key, list] of all) {
    if (openChats.has(key)) continue;
    for (const item of list) earliest = Math.min(earliest, addedAt.get(item.id) ?? Infinity);
  }
  if (earliest === Infinity) return;
  // Clamp against backward clock jumps so setTimeout never overflows 32-bit limits.
  const delay = Math.min(PENDING_STALE_MS, Math.max(0, earliest + PENDING_STALE_MS - Date.now()));
  sweepTimer = setTimeout(() => {
    sweepTimer = undefined;
    pruneExpiredPending();
  }, delay);
  if (typeof sweepTimer === 'object' && sweepTimer !== null && 'unref' in sweepTimer && typeof sweepTimer.unref === 'function') {
    sweepTimer.unref();
  }
}

/** Removes off-screen pending bubbles that have stayed in memory past `maxAgeMs`. */
export function pruneExpiredPending(nowMs = Date.now(), maxAgeMs = PENDING_STALE_MS): boolean {
  let changed = false;
  let nextAll: Map<string, Pending[]> | null = null;
  for (const [key, list] of all.entries()) {
    if (openChats.has(key)) continue;
    const kept = list.filter((item) => {
      const ts = addedAt.get(item.id);
      if (ts !== undefined && nowMs - ts >= maxAgeMs) {
        addedAt.delete(item.id);
        return false;
      }
      return true;
    });
    if (kept.length !== list.length) {
      changed = true;
      nextAll ??= new Map(all);
      if (kept.length) nextAll.set(key, kept);
      else nextAll.delete(key);
    }
  }
  if (changed && nextAll) {
    all = nextAll;
    notify();
  }
  scheduleSweep();
  return changed;
}

/** An open chat owns expiry until it leaves or switches conversations. */
export function retainOpenChatPending(target: ChatDraftTarget) {
  if (!target.session || !target.device) return;
  const key = chatDraftKey(target);
  openChats.set(key, (openChats.get(key) ?? 0) + 1);
  scheduleSweep();
  return () => {
    const count = openChats.get(key) ?? 0;
    if (count > 1) openChats.set(key, count - 1);
    else openChats.delete(key);
    scheduleSweep();
  };
}

/** Drops every pending bubble and in-flight send-now claim belonging to a forgotten computer. */
export function forgetPending(machine: string) {
  let changed = false;
  let nextAll: Map<string, Pending[]> | null = null;
  for (const [key, list] of all.entries()) {
    if (keyMachine(key) === machine) {
      changed = true;
      nextAll ??= new Map(all);
      nextAll.delete(key);
      for (const item of list) addedAt.delete(item.id);
    }
  }
  if (nextAll) all = nextAll;
  for (const key of [...sendingQueues.keys()]) {
    try {
      const parsed: unknown = JSON.parse(key);
      if (Array.isArray(parsed) && typeof parsed[0] === 'string' && keyMachine(parsed[0]) === machine) {
        sendingQueues.delete(key);
        changed = true;
      }
    } catch {
      // Ignore malformed keys.
    }
  }
  scheduleSweep();
  if (changed) notify();
}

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
  const nextIds = new Set(next.map((item) => item.id));
  for (const item of had) {
    if (!nextIds.has(item.id)) addedAt.delete(item.id);
  }
  all = new Map(all);
  if (next.length) all.set(key, next);
  else all.delete(key);
  scheduleSweep();
  notify();
}

export function addPending(target: ChatDraftTarget, entry: Omit<Pending, 'id'>) {
  pruneExpiredPending();
  const id = ++serial;
  if (target.session && target.device) addedAt.set(id, Date.now());
  updatePending(target, (current) => [...current, { id, ...entry }]);
  return id;
}

// History updates may change a bubble's cursor while the control reply is on its way.
export function queuedNowReceipt(pending: Pending[], turn: string) {
  const ids = new Set(pending.filter((p) => queuedForNow(p, turn)).map((p) => p.id));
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
