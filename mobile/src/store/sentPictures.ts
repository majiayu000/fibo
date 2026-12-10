// Copies of the pictures this phone sent, so its own bubbles show them: the computer keeps
// the pictures, and the conversation's log holds only a tag (2026-11-10 walk).
import { useSyncExternalStore } from 'react';
import type { Picture } from '@/ui/pictures';
import { keepNewest, pairLogged, type SentPictures } from '@/ui/sent';
import { keepCopy, readJson, remove, writeJson } from './files';

const DIR = 'sent-pictures';
const INDEX = 'index.json';
/** About a month of sending pictures now and then; each copy is under 1 MB. */
const MOST = 80;

let loaded = false;
let sent: SentPictures[] = [];
const listeners = new Set<() => void>();

function current(): SentPictures[] {
  if (!loaded) {
    loaded = true;
    sent = readJson<SentPictures[]>(DIR, INDEX, []);
  }
  return sent;
}

/** Keeps local copies only when each can be mapped back to its exact uploaded path. */
let copySequence = 0;
/** Returns the copies' id, for `pairSent` once the log has the message; null when none were kept. */
export function rememberSent(machine: string, terminal: string, session: string | null, uploads: string[], pictures: Picture[]): string | null {
  if (!uploads.length) return null;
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
  if (!files.length) return null;
  const { kept, dropped } = keepNewest([...current(), { machine, terminal, session, paths, files, id: stamp }], MOST);
  for (const d of dropped) d.files.forEach(remove);
  save(kept);
  return stamp;
}

function save(next: SentPictures[]) {
  if (next === sent) return;
  loaded = true;
  sent = next;
  writeJson(DIR, INDEX, sent);
  listeners.forEach((l) => l());
}

/** The log line that retired send `id`'s bubble: from now on it shows these copies. */
export const pairSent = (id: string, at: number, text: string) => save(pairLogged(current(), id, at, text));

/** Unpairing a computer removes its local picture copies and index entries. */
export function forgetSentPictures(machine: string) {
  const list = current();
  const dropped = list.filter((x) => x.machine === machine);
  if (!dropped.length) return;
  for (const d of dropped) d.files.forEach(remove);
  save(list.filter((x) => x.machine !== machine));
}

export const useSentPictures = () =>
  useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    current,
  );
