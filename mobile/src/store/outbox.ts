// An offline message keeps its original machine and session as well as its write's state.
import { useSyncExternalStore } from 'react';
import { outboxState, type Unsent } from '../remote/outbox-flow';
import { requestId } from '../remote/named';
import { persisted } from './kv';
export { outboxState, type Unsent } from '../remote/outbox-flow';

const box = persisted<{ items: Unsent[] }>('mooring.outbox', { items: [] });
export const outboxReady = box.ready;
export const reloadOutbox = () => box.reload();

export async function enqueue(u: Omit<Unsent, 'id' | 'at' | 'state' | 'error'>) {
  const item: Unsent = { ...u, id: requestId(), at: Date.now() / 1000, state: 'queued' };
  await box.set((v) => ({ items: [...v.items, item] }));
  return item;
}

export function drop(id: string) {
  return box.set((v) => ({ items: v.items.filter((x) => x.id !== id) }));
}

async function begin(id: string) {
  let began = false;
  await box.set((v) => ({
    items: v.items.map((x) => {
      if (x.id !== id || outboxState(x) !== 'queued') return x;
      began = true;
      return { ...x, state: 'unconfirmed' };
    }),
  }));
  return began;
}

function refuse(id: string, error: string) {
  return box.set((v) => ({
    items: v.items.map((x) => (x.id === id && outboxState(x) === 'unconfirmed' ? { ...x, state: 'refused', error } : x)),
  }));
}

/** Only a recorded refusal permits explicitly starting a different request. */
export function retry(id: string) {
  return box.set((v) => ({
    items: v.items.map((x) => (x.id === id && x.state === 'refused'
      ? { ...x, id: requestId(), at: Date.now() / 1000, state: 'queued', error: undefined }
      : x)),
  }));
}

export const outboxPersistence = { begin, drop, refuse };
export const unsent = () => box.get().items;
export const useOutbox = () => useSyncExternalStore(box.subscribe, box.get).items;
