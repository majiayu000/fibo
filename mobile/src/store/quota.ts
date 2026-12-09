// The last reading each computer gave, kept on this phone so a computer that went offline
// still shows what it said, marked as such. It only ever comes from that computer; the
// phone asks nobody else. One entry per computer, to stay under the ~2 KB limit per value.
import { fileKv, persistedFile } from './fileKv';

export type QuotaLevel = 'low' | 'mid' | 'high';
export type QuotaWindow = { minutes: number; level?: QuotaLevel; used: number; resets_at: number };
export type QuotaReading = { agent: string; agent_name?: string; plan?: string; at: number; fresh_until?: number | null; windows: QuotaWindow[] };
export type QuotaSaved = { device?: string; agents: QuotaReading[] | null };

/** A reading can be shown only by the pairing that obtained it. */
export function quotaForPairing(saved: QuotaSaved, device: string) {
  return saved.device === device ? saved.agents : null;
}

const entry = (id: string) => `mooring.quota.${id.replace(/[^A-Za-z0-9._-]/g, '_')}`;
const stores = new Map<string, ReturnType<typeof persistedFile<QuotaSaved>>>();

export function quotaStore(machine: string) {
  let s = stores.get(machine);
  if (!s) {
    // The computer's next answer replaces the copy, so an unreadable one must not refuse it.
    s = persistedFile<QuotaSaved>(entry(machine), { agents: null }, { replaceable: true });
    stores.set(machine, s);
  }
  return s;
}

/** Unpairing a computer drops what it said. */
export function forgetQuota(machine: string) {
  stores.delete(machine);
  return fileKv.del(entry(machine)).catch(() => undefined);
}
