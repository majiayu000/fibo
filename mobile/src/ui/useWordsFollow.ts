// A conversation picked back up runs in another terminal, by this phone or at the computer. What
// was written for it and not sent is kept by terminal, so it goes along once that is known.
import { useLayoutEffect } from 'react';
import { type ChatDraftTarget, followChatDraft } from '../store/chatDraft';
import { rehome } from '../store/outbox';

export function useWordsFollow(target: ChatDraftTarget, live: boolean, focused: boolean) {
  useLayoutEffect(() => {
    if (!live || !target.device || !target.session) return;
    void rehome({ machine: target.machine, device: target.device, session: target.session }, target.terminal);
  }, [target, live]);
  // An older visit can stay mounted beneath the live chat. Only the visible
  // composer takes drafts, including any that came back while it was away.
  useLayoutEffect(() => {
    if (!focused || !live || !target.device || !target.session) return;
    return followChatDraft(target);
  }, [target, live, focused]);
}
