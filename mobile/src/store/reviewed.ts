// Which files of a diff you ticked 看过, kept on this phone only. A tick holds for the
// change shown: a different patch or summary needs a fresh tick.
import { useCallback, useSyncExternalStore } from 'react';
import { persistedFile } from './fileKv';
import { oops } from '../ui/oops';
import { tr } from '../i18n';

const MAX_REVIEWED = 500;
let ticksStore: ReturnType<typeof persistedFile<{ seen: Record<string, string> }>> | null = null;
function ticks() {
  return (ticksStore ??= persistedFile<{ seen: Record<string, string> }>('mooring.reviewed', { seen: {} }));
}

/** A short fingerprint of a patch, enough to notice it changed. */
export function fingerprint(text: string): string {
  let h = 2166136261;
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 16777619) >>> 0;
  return `${text.length.toString(36)}.${h.toString(36)}`;
}

export type ReviewFile = { path: string; added: number; removed: number; status: string; patch: string; truncated?: boolean };

/** A summary has no patch, and a capped patch may keep the same prefix after more edits.
 * Compare what the phone was shown; matching counts cannot prove unseen text is unchanged. */
export function reviewFingerprint(file: ReviewFile, summary: boolean): string {
  const patch = fingerprint(file.patch);
  if (!summary && file.patch && !file.truncated) return patch;
  const metadata = [summary, !!file.truncated, file.status, file.added, file.removed];
  return `${patch}:${fingerprint(JSON.stringify(metadata))}`;
}

const key = (machine: string, cwd: string, path: string) => `${machine}|${cwd}|${path}`;

export function useReviewed(machine: string, cwd: string, summary: boolean) {
  const store = ticks();
  const { seen } = useSyncExternalStore(store.subscribe, store.get);
  const has = useCallback(
    (file: ReviewFile) => seen[key(machine, cwd, file.path)] === reviewFingerprint(file, summary),
    [seen, machine, cwd, summary],
  );
  const toggle = useCallback(
    (file: ReviewFile) => {
      const k = key(machine, cwd, file.path);
      const fp = reviewFingerprint(file, summary);
      store.set((v) => {
        const next = { ...v.seen };
        if (v.seen[k] === fp) delete next[k];
        else {
          delete next[k];
          next[k] = fp;
          const keys = Object.keys(next);
          if (keys.length > MAX_REVIEWED) {
            for (const oldest of keys.slice(0, keys.length - MAX_REVIEWED)) delete next[oldest];
          }
        }
        return { seen: next };
      }).catch(() => oops(tr('未能保存「看过」标记，请重试')));
    },
    [store, machine, cwd, summary],
  );
  return { has, toggle };
}

/** Drops all reviewed-file ticks belonging to a forgotten computer. */
export async function forgetReviewed(machine: string): Promise<void> {
  const prefix = `${machine}|`;
  const store = ticks();
  try {
    await store.ready;
    if (!Object.keys(store.get().seen).some((k) => k.startsWith(prefix))) return;
    await store.set((v) => {
      let removed = false;
      const next: Record<string, string> = {};
      for (const [k, val] of Object.entries(v.seen)) {
        if (k.startsWith(prefix)) removed = true;
        else next[k] = val;
      }
      return removed ? { seen: next } : v;
    });
  } catch {
    // Do not overwrite an unreadable file or fail unpairing on best-effort cache cleanup.
  }
}
