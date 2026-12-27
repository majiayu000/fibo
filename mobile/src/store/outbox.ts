// What you wrote while the computer was out of reach: kept on this phone, shown in the
// inbox's 「未发送」 and under the conversation, and sent as soon as it is back.
import { useSyncExternalStore } from 'react';
import { tr } from '../i18n';
import { persistedFile } from './fileKv';

export type HeldDraft = { held: string; draftInstance?: string };

export type Unsent = {
  id: string; machine: string; terminal: string; session: string; text: string; at: number; error?: string;
  /** The pairing at enqueue time. Older rows can have no known owner. */
  device?: string | null;
  /** When it was first sent (ms), 0 before that. Rows from before 2026-12-22 do not say. */
  tried?: number;
  /** How the first send went, the same on every resend: the computer refuses an id used for something else. */
  how?: 'queue' | 'steer';
  /** The computer's last refusal while this row is being tried again. */
  was?: string;
  /** The computer will not run this id again: a resend needs a new one, once the person has looked. */
  spent?: boolean;
  /** Words found in the computer's input box, which held this back; its `error` is set too. */
  held?: string;
  /** The full draft's revision. Only join carries it from a held row into a send. */
  draftInstance?: string;
  /** Pictures already on the computer, by the paths `image` gave. */
  images?: string[];
  /** Meant for the step at hand, while there is one. */
  steer?: true;
};

/** How long the computer remembers a request id: `REQUEST_KEPT_SECS` on the host. */
const RECEIPT_LIFETIME_MS = 24 * 60 * 60 * 1000;
const newId = () => `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;

const box = persistedFile<{ items: Unsent[] }>('mooring.outbox', { items: [] });
export const outboxReady = box.ready;
export const reloadOutbox = () => box.reload();

export async function enqueue(u: Omit<Unsent, 'id' | 'at' | 'device'> & { device: string }) {
  const item: Unsent = { ...u, id: newId(), at: Date.now() / 1000, tried: 0 };
  await box.set((v) => ({ items: [...v.items, item] }));
  return item;
}

/**
 * The row to send now, or nothing when it was deleted meanwhile. Saved as tried before a byte
 * leaves. One first sent longer ago than the computer remembers its id could run twice, so it
 * waits for the person instead.
 */
export async function claim(id: string, how?: 'queue' | 'steer'): Promise<Unsent | undefined> {
  const now = Date.now();
  await box.set((v) => {
    const u = v.items.find((x) => x.id === id && !x.error);
    if (!u) return v;
    const tried = u.tried ?? u.at * 1000;
    let next: Unsent = u;
    if (tried === 0) next = { ...u, tried: now, ...(how ? { how } : {}) };
    else if (now - tried >= RECEIPT_LIFETIME_MS) {
      next = { ...u, spent: true, error: tr('隔了一天以上，不确定之前发出去没有。请先看一眼原对话再决定要不要重发') };
    }
    return next === u ? v : { items: v.items.map((x) => (x === u ? next : x)) };
  });
  return box.get().items.find((u) => u.id === id && !u.error);
}

export function drop(id: string) {
  return box.set((v) => ({ items: v.items.filter((x) => x.id !== id) }));
}

/**
 * `refused`: the computer said so itself. The same refusal twice may be its kept answer to an
 * id it already used up, which every further resend would only repeat.
 */
export function mark(id: string, error: string, refused = false) {
  return box.set((v) => ({
    items: v.items.map((x) => (x.id === id ? { ...x, error, was: undefined, spent: refused && x.was === error } : x)),
  }));
}

/**
 * Tries a failed one again: the pump picks it up once its error is gone. A spent row goes
 * under a new id, so ask the person first: its words may already be there.
 */
export function retry(id: string) {
  return box.set((v) => ({
    items: v.items.map((x) => {
      if (x.id !== id) return x;
      if (x.spent) return { ...x, id: newId(), tried: 0, how: undefined, was: undefined, spent: undefined, error: undefined, held: undefined, draftInstance: undefined };
      // Held back is not a refusal: the same answer again says nothing about the id.
      // Nor does a yes to sending both outlast the words it was given for: look again.
      return { ...x, was: x.held === undefined ? x.error : undefined, error: undefined, held: undefined, draftInstance: undefined };
    }),
  }));
}

/** The computer typed nothing over `words` left in its input box. Its id is as good as unused. */
export function hold(id: string, { held, draftInstance }: HeldDraft, error: string) {
  return box.set((v) => ({
    items: v.items.map((x) => (x.id === id ? { ...x, error, held, draftInstance, tried: 0, how: undefined, was: undefined, spent: undefined } : x)),
  }));
}

/** The person has seen the words in the box and wants both sent as one message. */
export function join(id: string, instance: string) {
  return box.set((v) => ({
    items: v.items.map((x) => x.id === id && x.held !== undefined && x.draftInstance === instance
      ? { ...x, error: undefined, held: undefined } : x),
  }));
}

/**
 * The conversation runs in another terminal now. One never typed goes there as new: the
 * computer ties an id to its terminal. One that may have arrived waits for the person.
 */
export async function rehome(of: { machine: string; device: string; session: string }, terminal: string) {
  const left = (x: Unsent) => x.machine === of.machine && x.device === of.device && x.session === of.session && x.terminal !== terminal;
  if (!box.get().items.some(left)) return;
  await box.set((v) => ({
    items: v.items.map((x) => {
      if (!left(x)) return x;
      if (x.tried === 0) return { ...x, terminal, id: newId(), held: undefined, how: undefined, was: undefined, spent: undefined, draftInstance: undefined };
      return { ...x, terminal, spent: true, was: undefined, draftInstance: undefined, error: x.error ?? tr('对话换了终端，不确定这句之前发出去没有。请先看一眼再决定要不要重发') };
    }),
  }));
}

export const unsent = () => box.get().items;
export const useOutbox = () => useSyncExternalStore(box.subscribe, box.get).items;
