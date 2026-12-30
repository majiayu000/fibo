// Conversations with no running terminal, as the lists show them: a card made of what the
// computer says, named by its session. Nothing here decides a state; the words are the host's.
import type { Card, Machine, Other, OtherKind } from '../remote/types';

/** A card, or one made from an `Other`: then `other` says why it has no terminal. */
export type Shown = Card & { other?: OtherKind };

export const otherId = (session: string) => `session:${session}`;

export function otherCard({ kind, detail, resumable: _, ...same }: Other): Shown {
  const asks = kind === 'background' && same.phase === 'waiting';
  return { ...same, id: otherId(same.session), tab: '', other: kind, ...(asks ? { waiting: detail } : { doing: detail }) };
}

/** Kept per `Other`, which the hub reuses while it does not change: its row need not redraw. */
const made = new WeakMap<Other, Shown>();
export function otherCards(m: Machine): Shown[] {
  return (m.others ?? []).map((o) => {
    const card = made.get(o) ?? otherCard(o);
    made.set(o, card);
    return card;
  });
}

/** A terminal can change hands between the tap and the first list. Only an unbound row
 *  follows the terminal alone. A history row has no real terminal. */
export function chatParams(machine: string, c: Shown) {
  if (!c.session) return { machine, terminal: c.id };
  return c.other ? { machine, session: c.session } : { machine, terminal: c.id, session: c.session };
}

/** An Agent that was asked for and is not up: worth a row while it may need you, or has words to give back. */
export const launchShown = (c: Card) => !!c.launch && (c.launch.state !== 'exited' || !!c.launch.prompt);
/** Its start went wrong or is taking too long. */
export const launchTrouble = (c: Card) => c.launch?.state === 'failed' || c.launch?.state === 'late';

/** Under way with no terminal here: its last open call is not where it stopped. */
export const runsElsewhere = (o: Other | undefined): boolean => !!o && o.kind !== 'ended' && o.phase !== 'idle';
