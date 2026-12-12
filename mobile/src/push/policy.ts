// Local SDK cleanup and a computer's opt-out have independent acknowledgements.
// If the settings file cannot be written, never let its stale true win in memory.
import type { Settings } from '../store/settings';

type Store = {
  get(): Settings;
  set(update: (s: Settings) => Settings): Promise<void>;
};

export function registrationPolicy(store: Store, warn: (kind: 'storage' | 'native') => void, changed: () => void = () => {}) {
  let warned = false;
  const stops = new Set<string>();

  function effective(s = store.get()): Settings {
    if (!stops.size) return s;
    const push = { ...s.push };
    for (const key of stops) {
      if (push[key] === true) push[key] = false;
    }
    return { ...s, push };
  }

  async function retry() {
    const pending = [...stops];
    if (!pending.length) return;
    try {
      await store.set(effective);
      for (const key of pending) stops.delete(key);
      changed();
    } catch {
      // The provider can still send the pending stop, including on alternate relays.
      warn('storage');
    }
  }

  return {
    effective, retry,
    blocked: (key: string) => stops.has(key),
    async denied() {
      const { push } = store.get();
      const before = stops.size;
      for (const key of Object.keys(push ?? {})) {
        if (push[key] === true) stops.add(key);
      }
      if (stops.size !== before) changed();
      await retry();
    },
    async cleanup(pending: boolean) {
      if (pending && !warned) warn('native');
      warned = pending;
      try {
        await store.set(s => Boolean(s.pushCleanupPending) === pending ? s : { ...s, pushCleanupPending: pending });
      } catch {
        warn('storage');
      }
    },
  };
}
export type Policy = ReturnType<typeof registrationPolicy>;
