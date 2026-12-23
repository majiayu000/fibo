// The approval a card shows: what it wants to run, as the machine read it off the screen.
import { useIsFocused } from 'expo-router';
import { useCallback, useEffect, useMemo, useState } from 'react';
import { type Ask, askFrom } from '../ui/parse';
import { tr } from '../i18n';
import { type Card, remote } from './hub';
import { approvalScope } from './agentControl';
import { unanswerable, untilRead } from './askRead';

type AskReply = NonNullable<Parameters<typeof askFrom>[0]> & { session?: string; turn?: string; question?: string; instance?: string };

export const useAsk = (machine: string, card: Card | undefined, online: boolean, device: string | undefined): Ask =>
  useAskRead(machine, card, online, device).ask;

/** `why`: the last read failed, in the computer's words; it is being tried again, and `retry` tries now. */
export function useAskRead(machine: string, card: Card | undefined, online: boolean, device: string | undefined): { ask: Ask; why: string; retry: () => void } {
  const question = card?.approval ?? '';
  // Commands can ask in the same words and publish within the same second.
  const moved = card?.updated;
  const terminal = card?.id;
  const [session, turn, instance] = approvalScope(card);
  const target = useMemo(() => ({ machine, device, terminal, online, question, session, turn, instance }), [machine, device, terminal, online, question, session, turn, instance]);
  const [reply, setReply] = useState<{ target: typeof target; ask: Ask } | null>(null);
  const [failure, setFailure] = useState<{ target: typeof target; why: string } | null>(null);
  const [asked, setAsked] = useState(0);
  // A screen another one covers asks nothing; it asks again when it comes back.
  const focused = useIsFocused();
  // Asked again as the card's log moves: what it said stays up until the new reply, or the row
  // would change height and lose its command under a finger each time. `answer` carries what
  // was shown, so the computer refuses it if the screen has moved on meanwhile.
  useEffect(() => {
    const { machine, device, terminal, online, question, session, turn, instance } = target;
    if (!focused || !question || !online || !terminal || !session) return;
    return untilRead<AskReply>(
      async () => {
        const r = remote(machine);
        if (!r) throw new Error(tr('电脑没连上'));
        const data = await r.request<AskReply>('ask', { terminal, session, turn });
        // A computer from before reads were scoped names no conversation: not to be answered here,
        // and asking again would not change that.
        const another = data.session !== undefined && (data.session !== session || data.turn !== turn || data.question !== question
          || (!!instance && instance !== data.instance));
        if (another) throw new Error(tr('电脑上问的已经不是这一条了'));
        return data;
      },
      (data) => {
        setFailure(null);
        if (data.session === undefined) return;
        const ask = askFrom(data, question);
        setReply({ target, ask: device && instance ? { ...ask, device, instance } : ask });
      },
      (why) => setFailure({ target, why }),
    );
  }, [target, moved, focused, asked]);
  const why = failure?.target === target ? failure.why : '';
  const read = reply?.target === target ? reply.ask : undefined;
  return {
    // One object as long as nothing changes: a new one each render would redraw rows for nothing.
    ask: useMemo(() => (!read ? askFrom(null, question) : why ? unanswerable(read) : read), [read, why, question]),
    why,
    retry: useCallback(() => setAsked((n) => n + 1), []),
  };
}
