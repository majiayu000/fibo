// A conversation's drafts stay here when its composer unmounts. They live in memory,
// bounded by LRU entry count, per-chat saved-draft cap and total base64 image footprint.
import { useLayoutEffect, useSyncExternalStore } from 'react';
import type { Picture } from '@/ui/pictures';

export type DraftBody = { text: string; pictures: Picture[]; replyTo?: string };
export type ChatDraft = DraftBody & { saved?: DraftBody[] };
export type ChatDraftTarget = { machine: string; device: string | undefined; terminal: string; session: string | null };
type Edit = (draft: ChatDraft) => ChatDraft;
export type UpdateChatDraft = (edit: Edit, reason?: 'recovery') => void;

/** Maximum distinct conversation drafts kept in memory. */
export const MAX_CHAT_DRAFTS = 50;
/** Maximum recovered failed-send drafts kept per conversation. */
export const MAX_SAVED_DRAFTS = 5;
/** Maximum total base64 characters held across all in-memory drafts (~16 MiB). */
export const MAX_DRAFT_PICTURE_BYTES = 16 * 1024 * 1024;

export const EMPTY_DRAFT: ChatDraft = { text: '', pictures: [] };
const all = new Map<string, ChatDraft>();
type DraftListener = (source?: ChatDraftTarget) => void;
const listeners = new Set<DraftListener>();
const subscribe = (listener: DraftListener) => {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
};
const changed = (source?: ChatDraftTarget) => listeners.forEach((listener) => listener(source));

export const chatDraftKey = ({ machine, device, terminal, session }: ChatDraftTarget) =>
  JSON.stringify([machine, device, terminal, session]);

export const chatDraft = (target: ChatDraftTarget) =>
  target.device ? all.get(chatDraftKey(target)) ?? EMPTY_DRAFT : EMPTY_DRAFT;

export const hasWords = (draft: ChatDraft) => hasContent(draft) || !!draft.saved?.length;

function hasContent(draft: DraftBody) {
  return draft.text.length > 0 || draft.pictures.length > 0;
}

function bodyPictureBytes(body: DraftBody): number {
  let bytes = 0;
  for (const p of body.pictures) bytes += p.base64.length;
  return bytes;
}

function draftPictureBytes(draft: ChatDraft): number {
  let bytes = bodyPictureBytes(draft);
  if (draft.saved) {
    for (const s of draft.saved) bytes += bodyPictureBytes(s);
  }
  return bytes;
}

function capSaved(draft: ChatDraft): ChatDraft {
  if (!draft.saved || draft.saved.length <= MAX_SAVED_DRAFTS) return draft;
  return { ...draft, saved: draft.saved.slice(-MAX_SAVED_DRAFTS) };
}

function evict(keepKey?: string) {
  // Evict least-recently-updated entries over the conversation cap.
  if (all.size > MAX_CHAT_DRAFTS) {
    for (const key of all.keys()) {
      if (all.size <= MAX_CHAT_DRAFTS) break;
      if (key === keepKey) continue;
      all.delete(key);
    }
  }
  // Evict least-recently-updated picture-bearing drafts if base64 memory exceeds budget.
  let total = 0;
  for (const draft of all.values()) total += draftPictureBytes(draft);
  if (total <= MAX_DRAFT_PICTURE_BYTES) return;
  for (const [key, draft] of all.entries()) {
    if (total <= MAX_DRAFT_PICTURE_BYTES) break;
    if (key === keepKey) continue;
    const bytes = draftPictureBytes(draft);
    if (bytes > 0) {
      all.delete(key);
      total -= bytes;
    }
  }
  // If the current draft alone still exceeds the budget via recovered saved drafts, drop the oldest saved entries.
  if (total > MAX_DRAFT_PICTURE_BYTES && keepKey) {
    const current = all.get(keepKey);
    if (current?.saved?.length) {
      const rest = [...current.saved];
      while (rest.length > 0 && total > MAX_DRAFT_PICTURE_BYTES) {
        const dropped = rest.shift()!;
        total -= bodyPictureBytes(dropped);
      }
      all.set(keepKey, rest.length ? { ...current, saved: rest } : { text: current.text, pictures: current.pictures, replyTo: current.replyTo });
    }
  }
}

function setRecent(key: string, draft: ChatDraft) {
  all.delete(key);
  all.set(key, capSaved(draft));
  evict(key);
}

/** Apply an edit to the current draft for the exact conversation, even after a remount. */
export function keepChatDraft(target: ChatDraftTarget, edit: Edit, reason?: 'recovery') {
  if (!target.device) return;
  const key = chatDraftKey(target);
  const before = all.get(key) ?? EMPTY_DRAFT;
  const draft = edit(before);
  if (draft === before) return;
  if (hasContent(draft) || draft.saved?.length) setRecent(key, draft);
  else if (!all.delete(key)) return;
  // Another page in the navigation stack must never collect an ordinary keystroke.
  changed(reason === 'recovery' ? target : undefined);
}

/** The composer that first recognizes a conversation takes the loose draft with it. */
export function adoptChatDraft(target: ChatDraftTarget) {
  if (!target.device || target.session === null) return;
  const key = chatDraftKey(target);
  const loose = chatDraftKey({ ...target, session: null });
  const draft = all.get(loose);
  if (!draft || all.has(key)) return;
  all.delete(loose);
  setRecent(key, draft);
  changed();
}

/** What was being written goes along when its conversation is picked back up in another terminal. */
export function moveChatDraft(from: ChatDraftTarget, to: ChatDraftTarget) {
  const [old, next] = [chatDraftKey(from), chatDraftKey(to)];
  const draft = all.get(old);
  if (!draft || !to.device || old === next) return;
  all.delete(old);
  const { saved, ...body } = draft;
  const there = all.get(next);
  setRecent(next, there ? restoreDraft({ ...there, saved: [...(there.saved ?? []), ...(saved ?? [])] }, body) : draft);
  changed();
}

function gatherFrom(from: ChatDraftTarget, to: ChatDraftTarget) {
  if (from.machine === to.machine && from.device === to.device && from.session === to.session && from.terminal !== to.terminal) {
    moveChatDraft(from, to);
  }
}

/** Everything written for this conversation while it was in other terminals. */
export function gatherChatDraft(to: ChatDraftTarget) {
  if (!to.device || to.session === null) return;
  for (const key of [...all.keys()]) {
    const [machine, device, terminal, session] = JSON.parse(key) as [string, string, string, string | null];
    gatherFrom({ machine, device, terminal, session }, to);
  }
}

/** A send can fail back into its old box after the new terminal is already open. */
export function followChatDraft(to: ChatDraftTarget) {
  gatherChatDraft(to);
  return subscribe((from) => {
    if (from) gatherFrom(from, to);
  });
}

/** Drops every in-memory draft belonging to a forgotten computer. */
export function forgetChatDraft(machine: string) {
  let removed = false;
  for (const key of [...all.keys()]) {
    try {
      const parsed: unknown = JSON.parse(key);
      if (Array.isArray(parsed) && parsed[0] === machine) {
        all.delete(key);
        removed = true;
      }
    } catch {
      // Ignore malformed keys.
    }
  }
  if (removed) changed();
}

export function useChatDraft(target?: ChatDraftTarget) {
  const machine = target?.machine;
  const device = target?.device;
  const terminal = target?.terminal;
  const session = target?.session ?? null;
  useLayoutEffect(() => {
    if (machine !== undefined && terminal !== undefined) adoptChatDraft({ machine, device, terminal, session });
  }, [machine, device, terminal, session]);
  const read = () => target ? chatDraft(target) : EMPTY_DRAFT;
  return useSyncExternalStore(subscribe, read, read);
}

export function editDraftText(current: ChatDraft, text: string, question: string | undefined, offline: boolean): ChatDraft {
  // Only editing a live question can retarget a saved answer.
  const replyTo = offline ? current.replyTo ?? question : question;
  return { ...current, text, replyTo: text ? replyTo : undefined };
}

/** A recovered message or an approval note must not replace an unsent edit. */
export function restoreDraft(current: ChatDraft, attempt: DraftBody): ChatDraft {
  return hasContent(current)
    ? { ...current, saved: [...(current.saved ?? []), attempt].slice(-MAX_SAVED_DRAFTS) }
    : { ...current, ...attempt };
}

/** Leave the box open for the next draft while the previous one is on its way. */
export async function sendDraft(update: UpdateChatDraft, attempt: DraftBody, send: () => Promise<boolean>) {
  update((current) => ({ ...current, ...EMPTY_DRAFT, replyTo: undefined }));
  let sent = false;
  try {
    sent = await send();
  } finally {
    if (!sent && hasContent(attempt)) {
      update((current) => restoreDraft(current, attempt), 'recovery');
    }
  }
}

/** Bring a saved draft into the box and keep any text or pictures the user was editing. */
export function takeSavedDraft(draft: ChatDraft): ChatDraft {
  const [next, ...rest] = draft.saved ?? [];
  if (!next) return draft;
  if (hasContent(draft)) rest.push({ text: draft.text, pictures: draft.pictures, replyTo: draft.replyTo });
  return rest.length ? { ...next, saved: rest.slice(-MAX_SAVED_DRAFTS) } : next;
}
