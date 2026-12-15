// The approval a card shows: what it wants to run, as the machine read it off the screen.
import { useIsFocused } from 'expo-router';
import { useEffect, useMemo, useState } from 'react';
import { type Ask, askFrom } from '../ui/parse';
import { type Card, remote } from './hub';
import { approvalScope } from './agentControl';

export function useAsk(machine: string, card: Card | undefined, online: boolean, device: string | undefined): Ask {
  const question = card?.approval ?? '';
  // Commands can ask in the same words and publish within the same second.
  const moved = card?.updated;
  const terminal = card?.id;
  const [session, turn, instance] = approvalScope(card);
  const target = useMemo(() => ({ machine, device, terminal, online, question, session, turn, instance }), [machine, device, terminal, online, question, session, turn, instance]);
  const [reply, setReply] = useState<{ target: typeof target; ask: Ask } | null>(null);
  // A screen another one covers asks nothing; it asks again when it comes back.
  const focused = useIsFocused();
  // Asked again as the card's log moves: what it said stays up until the new reply, or the row
  // would change height and lose its command under a finger each time. `answer` carries what
  // was shown, so the computer refuses it if the screen has moved on meanwhile.
  useEffect(() => {
    const { machine, device, terminal, online, question, session, turn, instance } = target;
    const r = focused && question && online && terminal ? remote(machine) : null;
    if (!r || !terminal || !session) return;
    let live = true;
    type AskReply = NonNullable<Parameters<typeof askFrom>[0]> & { session?: string; turn?: string; question?: string; instance?: string };
    r.request<AskReply>('ask', { terminal, session, turn })
      .then((data) => {
        if (live && data.session === session && data.turn === turn && data.question === question) {
          if (instance && instance !== data.instance) return;
          const ask = askFrom(data, question);
          setReply({ target, ask: device && instance ? { ...ask, device, instance } : ask });
        }
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [target, moved, focused]);
  return reply?.target === target ? reply.ask : askFrom(null, question);
}
