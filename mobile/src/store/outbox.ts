// What you wrote while the computer was out of reach: kept on this phone, shown in the
// inbox's 「未发送」 and under the conversation, and sent as soon as it is back.
import { useSyncExternalStore } from 'react';
import { persistedFile } from './fileKv';

export type Unsent = {
  id: string; machine: string; terminal: string; session: string; text: string; at: number; error?: string;
  /** The pairing at enqueue time. Older rows can have no known owner. */
  device?: string | null;
};

const box = persistedFile<{ items: Unsent[] }>('mooring.outbox', { items: [] });
export const outboxReady = box.ready;
export const reloadOutbox = () => box.reload();

export async function enqueue(u: Omit<Unsent, 'id' | 'at' | 'device'> & { device: string }) {
  const item = { ...u, id: `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`, at: Date.now() / 1000 };
  await box.set((v) => ({ items: [...v.items, item] }));
  return item;
}

/** Give an already queued deletion time to commit before an automatic send. */
export async function stillQueued(id: string) {
  await box.set((v) => v);
  return box.get().items.some((u) => u.id === id && !u.error);
}

export function drop(id: string) {
  return box.set((v) => ({ items: v.items.filter((x) => x.id !== id) }));
}

export function mark(id: string, error: string) {
  return box.set((v) => ({ items: v.items.map((x) => (x.id === id ? { ...x, error } : x)) }));
}

/** Tries a failed one again: the pump picks it up once its error is gone. */
export function retry(id: string) {
  return box.set((v) => ({ items: v.items.map((x) => (x.id === id ? { ...x, error: undefined } : x)) }));
}

export const unsent = () => box.get().items;
export const useOutbox = () => useSyncExternalStore(box.subscribe, box.get).items;
