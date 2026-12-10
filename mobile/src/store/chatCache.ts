// The last messages of each conversation seen, kept on this phone: opened while the computer
// is away, a conversation shows what it said last time instead of nothing (2026-11-10 walk).
import { sha256 } from '@noble/hashes/sha2.js';
import { hex, utf8 } from '../remote/bytes';
import { dropJson, dropJsonWhere, keepNewestFiles, readJson, writeJson } from './files';

const DIR = 'chat-cache';
/** Conversations kept: the ones opened most lately. */
const MOST_CHATS = 40;
/** As many as the first page the computer sends. */
export const CACHED = 50;

export type Cached<M> = { machine?: string; session: string; messages: M[]; saved: number };

// The extra dot keeps older files without a pairing outside this filename scheme.
const file = (machine: string, terminal: string, device: string) =>
  `pair.${hex(sha256(utf8(JSON.stringify([machine, device, terminal]))))}.json`;

export function cachedChat<M>(machine: string, terminal: string, device: string | undefined): Cached<M> | null {
  if (!device) return null;
  const c = readJson<Cached<M> | null>(DIR, file(machine, terminal, device), null);
  return c && Array.isArray(c.messages) && c.messages.length ? c : null;
}

export function cacheChat<M>(machine: string, terminal: string, session: string, messages: M[], device: string | undefined) {
  if (!device) return;
  const name = file(machine, terminal, device);
  if (!messages.length) {
    dropJson(DIR, name);
    return;
  }
  writeJson(DIR, name, { machine, session, messages: messages.slice(-CACHED), saved: Date.now() / 1000 });
  keepNewestFiles(DIR, MOST_CHATS);
}

/** Drops cached conversations for a forgotten computer, including older files written before `machine` was tagged. */
export function forgetChatCache(machine: string, device?: string, terminals?: string[]) {
  if (device && terminals?.length) {
    for (const terminal of terminals) dropJson(DIR, file(machine, terminal, device));
  }
  dropJsonWhere(DIR, (value) => value !== null && typeof value === 'object' && (value as { machine?: unknown }).machine === machine);
}
