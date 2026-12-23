// A conversation picked back up runs in another terminal, by this phone or at the computer. What
// was written for it and not sent is kept by terminal, so it goes along once that is known.
import { useLayoutEffect } from 'react';
import { type ChatDraftTarget, gatherChatDraft } from '../store/chatDraft';
import { rehome } from '../store/outbox';

export function useWordsFollow(target: ChatDraftTarget, live: boolean) {
  useLayoutEffect(() => {
    if (!live || !target.device || !target.session) return;
    gatherChatDraft(target);
    void rehome({ machine: target.machine, device: target.device, session: target.session }, target.terminal);
  }, [target, live]);
}
