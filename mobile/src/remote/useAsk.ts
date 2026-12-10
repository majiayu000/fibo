// The approval a card shows: what it wants to run, as the machine read it off the screen.
import { useIsFocused } from 'expo-router';
import { useEffect, useMemo, useState } from 'react';
import { type Ask, askFrom } from '../ui/parse';
import { type Card, remote } from './hub';

/** The conversation and turn to which a card's approval belongs. */
export function approvalScope(card: Card | undefined) {
  return [card?.session, card?.turn] as const;
}

export function useAsk(machine: string, card: Card | undefined, online: boolean): Ask {
  const question = card?.approval ?? '';
  // Commands can ask in the same words and publish within the same second.
  const moved = card?.updated;
  const terminal = card?.id;
  const [session, turn] = approvalScope(card);
  const target = useMemo(() => ({ machine, terminal, online, question, session, turn }), [machine, terminal, online, question, session, turn]);
  const [reply, setReply] = useState<{ target: typeof target; data: Parameters<typeof askFrom>[0] } | null>(null);
  // A screen another one covers asks nothing; it asks again when it comes back.
  const focused = useIsFocused();
  // Asked again as the card's log moves: what it said stays up until the new reply, or the row
  // would change height and lose its command under a finger each time. `answer` carries what
  // was shown, so the computer refuses it if the screen has moved on meanwhile.
  useEffect(() => {
    const { machine, terminal, online, question, session, turn } = target;
    const r = focused && question && online && terminal ? remote(machine) : null;
    if (!r || !terminal || !session) return;
    let live = true;
    const expectedTurn = turn ?? '';
    type AskReply = NonNullable<Parameters<typeof askFrom>[0]> & { session?: string; turn?: string; question?: string };
    r.request<AskReply>('ask', { terminal, session, turn: expectedTurn })
      .then((data) => {
        if (live && data.session === session && data.turn === expectedTurn && data.question === question) {
          setReply({ target, data });
        }
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [target, moved, focused]);
  return askFrom(reply?.target === target ? reply.data : null, question);
}
