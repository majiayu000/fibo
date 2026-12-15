// Direct send for hold-to-talk: sends only what was spoken, leaving any unsent text or
// pictures in the composer box untouched. Failed spoken sends recover into `saved` when
// a draft is already in the box, or into the box when it is empty.
import { type UpdateChatDraft, MAX_SAVED_DRAFTS } from '../store/chatDraft';

export async function sendSpoken(
  update: UpdateChatDraft,
  spoken: string,
  send: (text: string) => Promise<boolean>,
): Promise<boolean> {
  const text = spoken.trim();
  if (!text) return false;
  let sent = false;
  try {
    sent = await send(text);
    return sent;
  } finally {
    if (!sent) {
      const attempt = { text, pictures: [] };
      update((current) =>
        current.text.length > 0 || current.pictures.length > 0
          ? { ...current, saved: [...(current.saved ?? []), attempt].slice(-MAX_SAVED_DRAFTS) }
          : { ...current, ...attempt },
      );
    }
  }
}
