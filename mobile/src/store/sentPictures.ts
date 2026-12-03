// Copies of the pictures this phone sent, so its own bubbles show them: the computer keeps
// the pictures, and the conversation's log holds only a tag (2026-11-10 walk).
import { useSyncExternalStore } from 'react';
import type { Picture } from '@/ui/pictures';
import { keepNewest, type SentPictures } from '@/ui/sent';
import { keepCopy, readJson, remove, writeJson } from './files';

const DIR = 'sent-pictures';
const INDEX = 'index.json';
/** About a month of sending pictures now and then; each copy is under 1 MB. */
const MOST = 80;

let sent: SentPictures[] = readJson<SentPictures[]>(DIR, INDEX, []);
const listeners = new Set<() => void>();

/** Keeps local copies only when each can be mapped back to its exact uploaded path. */
let copySequence = 0;
export function rememberSent(machine: string, terminal: string, session: string | null, uploads: string[], pictures: Picture[]) {
  if (!uploads.length) return;
  const stamp = `${Date.now().toString(36)}-${++copySequence}`;
  const files: string[] = [];
  const paths: string[] = [];
  for (const [i, path] of uploads.entries()) {
    const picture = pictures[i];
    if (!picture) continue;
    const file = keepCopy(DIR, picture.uri, `${stamp}-${i}.jpg`);
    if (!file) continue;
    files.push(file);
    paths.push(path);
  }
  if (!files.length) return;
  const { kept, dropped } = keepNewest([...sent, { machine, terminal, session, paths, files }], MOST);
  for (const d of dropped) d.files.forEach(remove);
  sent = kept;
  writeJson(DIR, INDEX, sent);
  listeners.forEach((l) => l());
}

export const useSentPictures = () =>
  useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => sent,
  );
