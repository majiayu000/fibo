// What you wrote while the computer was out of reach: kept on this phone, shown in the
// inbox's 「未发送」 and under the conversation, and sent as soon as it is back.
import { useSyncExternalStore } from 'react';
import { persisted } from './kv';

export type Unsent = {
  id: string; machine: string; terminal: string; session: string; text: string; at: number; error?: string;
  /** null before its first send; absent in older saved rows whose send state is unknown. */
  device?: string | null;
};

const box = persisted<{ items: Unsent[] }>('mooring.outbox', { items: [] });
export const outboxReady = box.ready;
export const reloadOutbox = () => box.reload();

export async function enqueue(u: Omit<Unsent, 'id' | 'at' | 'device'>) {
  const item = { ...u, device: null, id: `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`, at: Date.now() / 1000 };
  await box.set((v) => ({ items: [...v.items, item] }));
  return item;
}

/** Persist the idempotency owner before the first attempt. A reload keeps that owner. */
export async function bindWriteDevice(id: string, device: string): Promise<string | undefined> {
  let owner: string | undefined;
  await box.set((v) => {
    const item = v.items.find((u) => u.id === id);
    if (!item || item.device === undefined) return v;
    owner = item.device ?? device;
    if (item.device !== null) return v;
    return { items: v.items.map((u) => (u.id === id ? { ...u, device } : u)) };
  });
  return owner;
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
