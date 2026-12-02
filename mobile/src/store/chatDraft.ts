// What is written in a conversation's box and not sent yet, kept per session. Held by the
// composer alone it went with the chat screen: back to the home screen and in again, the
// words were gone, and a deep link to another conversation carried them along.
// In memory only: it does not outlive the app.
import type { Picture } from '@/ui/pictures';

export type ChatDraft = { text: string; pictures: Picture[] };

const NONE: ChatDraft = { text: '', pictures: [] };
const all = new Map<string, ChatDraft>();
export const chatDraftKey = (machine: string, terminal: string, session: string | null) =>
  JSON.stringify([machine, terminal, session]);

/** What this conversation's box held when it was last seen. */
export const chatDraft = (machine: string, terminal: string, session: string | null) =>
  all.get(chatDraftKey(machine, terminal, session))
    ?? all.get(chatDraftKey(machine, terminal, null))
    ?? NONE;

/** The box as it is now; an empty one keeps nothing. */
export function keepChatDraft(machine: string, terminal: string, session: string | null, draft: ChatDraft) {
  const key = chatDraftKey(machine, terminal, session);
  // When the first session is recognized, its mounted box keeps the draft from before
  // recognition. An older box's late callback must leave a different unbound draft alone.
  if (session !== null) {
    const unbound = chatDraftKey(machine, terminal, null);
    const prior = all.get(unbound);
    if (prior?.text === draft.text && prior.pictures === draft.pictures) all.delete(unbound);
  }
  if (draft.text || draft.pictures.length) all.set(key, draft);
  else all.delete(key);
}
