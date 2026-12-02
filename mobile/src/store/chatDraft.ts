// A conversation's drafts stay here when its composer unmounts. They live in memory.
import { useLayoutEffect, useSyncExternalStore } from 'react';
import type { Picture } from '@/ui/pictures';

type DraftBody = { text: string; pictures: Picture[] };
export type ChatDraft = DraftBody & { saved?: DraftBody[] };
export type ChatDraftTarget = { machine: string; terminal: string; session: string | null };
type Edit = (draft: ChatDraft) => ChatDraft;
export type UpdateChatDraft = (edit: Edit) => void;

export const EMPTY_DRAFT: ChatDraft = { text: '', pictures: [] };
const all = new Map<string, ChatDraft>();
const listeners = new Set<() => void>();
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => listeners.delete(listener);
};
const changed = () => listeners.forEach((listener) => listener());

export const chatDraftKey = (machine: string, terminal: string, session: string | null) =>
  JSON.stringify([machine, terminal, session]);

export const chatDraft = (machine: string, terminal: string, session: string | null) =>
  all.get(chatDraftKey(machine, terminal, session)) ?? EMPTY_DRAFT;

function hasContent(draft: DraftBody) {
  return draft.text.length > 0 || draft.pictures.length > 0;
}

/** Apply an edit to the current draft for the exact conversation, even after a remount. */
export function keepChatDraft(machine: string, terminal: string, session: string | null, edit: Edit) {
  const key = chatDraftKey(machine, terminal, session);
  const before = all.get(key) ?? EMPTY_DRAFT;
  const draft = edit(before);
  if (draft === before) return;
  if (hasContent(draft) || draft.saved?.length) all.set(key, draft);
  else if (!all.delete(key)) return;
  changed();
}

/** The composer that first recognizes a conversation takes the loose draft with it. */
export function adoptChatDraft(machine: string, terminal: string, session: string | null) {
  if (session === null) return;
  const key = chatDraftKey(machine, terminal, session);
  const loose = chatDraftKey(machine, terminal, null);
  const draft = all.get(loose);
  if (!draft || all.has(key)) return;
  all.delete(loose);
  all.set(key, draft);
  changed();
}

export function useChatDraft(target?: ChatDraftTarget) {
  const machine = target?.machine;
  const terminal = target?.terminal;
  const session = target?.session ?? null;
  useLayoutEffect(() => {
    if (machine !== undefined && terminal !== undefined) adoptChatDraft(machine, terminal, session);
  }, [machine, terminal, session]);
  const read = () => target ? chatDraft(target.machine, target.terminal, target.session) : EMPTY_DRAFT;
  return useSyncExternalStore(subscribe, read, read);
}

/** Leave the box open for the next draft while the previous one is on its way. */
export async function sendDraft(update: UpdateChatDraft, attempt: DraftBody, send: () => Promise<boolean>) {
  update((current) => ({ ...current, ...EMPTY_DRAFT }));
  let sent = false;
  try {
    sent = await send();
  } finally {
    if (!sent && hasContent(attempt)) {
      update((current) => hasContent(current)
        ? { ...current, saved: [...(current.saved ?? []), attempt] }
        : { ...current, ...attempt });
    }
  }
}

/** Bring a saved draft into the box and keep any text or pictures the user was editing. */
export function takeSavedDraft(draft: ChatDraft): ChatDraft {
  const [next, ...rest] = draft.saved ?? [];
  if (!next) return draft;
  if (hasContent(draft)) rest.push({ text: draft.text, pictures: draft.pictures });
  return rest.length ? { ...next, saved: rest } : next;
}
