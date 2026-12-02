// The real quota store over phone storage whose first read fails: run in its own process by
// test/quota-cache.test.ts, since other files mock `store/quota` for the whole run.
import { mock } from 'bun:test';
mock.module('react-native', () => ({ Platform: { OS: 'web' }, Alert: { alert() {} } }));
mock.module('expo-secure-store', () => ({}));
const saved = new Map<string, string>();
let failRead = true;
(globalThis as { localStorage?: unknown }).localStorage = {
  getItem(k: string) {
    if (failRead) throw new Error('Keychain unavailable');
    return saved.get(k) ?? null;
  },
  setItem(k: string, v: string) { saved.set(k, v); },
  removeItem(k: string) { saved.delete(k); },
};
const { quotaForPairing, quotaStore } = await import('../../src/store/quota');
const store = quotaStore('mac');
const hydrated = await store.ready.then(() => true, () => false);
failRead = false;
const fresh = { agent: 'claude', at: 1, windows: [] };
const wrote = await store.set({ device: 'first', agents: [fresh] }).then(() => true, () => false);
const shown = quotaForPairing(store.get(), 'first')?.length ?? null;
const another = quotaForPairing(store.get(), 'next');
const key = [...saved.keys()][0];
saved.set(key, JSON.stringify({ agents: [fresh] }));
await store.reload();
const legacy = quotaForPairing(store.get(), 'next');
await store.set({ device: 'first', agents: [] });
const oldEmpty = quotaForPairing(store.get(), 'next');
const ownEmpty = quotaForPairing(store.get(), 'first');
const result = JSON.stringify({ hydrated, wrote, shown, another, legacy, oldEmpty, ownEmpty, saved: saved.size });
if (process.argv[2]) await Bun.write(process.argv[2], result);
else console.log(result);
