import { useState } from 'react';

export type Opening = { visible: boolean; id: number };

export const opened = (s: Opening): Opening => (s.visible ? s : { visible: true, id: s.id + 1 });
/** Keeps the id, so the sheet stays mounted for its closing animation. A late close of an
 *  earlier opening leaves the current one alone. */
export const closed = (s: Opening, id: number): Opening => (s.id === id ? { ...s, visible: false } : s);

/** One sheet's openings: keyed by `id`, each starts with fresh state and never shows
 *  what the last one read. */
export function useOpening() {
  const [now, set] = useState<Opening>({ visible: false, id: 0 });
  return { ...now, open: () => set(opened), close: () => set((s) => closed(s, now.id)) };
}
