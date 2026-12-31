// Which conversation an open page shows, as its terminal, its Agent and its space change under
// it. A page keeps the conversation it opened on: an ended one stays readable and says what the
// computer says became of it, and one that takes the terminal over is offered, not swapped in
// over words being written. Pure, so tests walk every state without React Native.
import type { Card, Machine, Other } from '../remote/types';
import type { Space } from './spaces';

/** The conversation this page has shown. `card` is the last one it had, `home` the space whose
 *  先不管 would take it off the lists. */
export type Held = { session: string; terminal: string; card?: Card; home?: string; ended: boolean };

export type Target = {
  /** opening: waiting for the first list after an open. live: as its card says. ended: no terminal runs it (`other` says more). aside: its space is
   *  put aside. closed: the terminal is gone and no conversation of it is known. */
  state: 'opening' | 'live' | 'ended' | 'aside' | 'closed';
  /** The terminal this conversation is or was in; '' when none is known. */
  terminal: string;
  /** Its card, in `live` only. */
  card?: Card;
  /** The running terminal it can still look at. */
  pane?: Card;
  /** What to read. null: no conversation yet; undefined: the computer is away and has not said. */
  session: string | null | undefined;
  other?: Other;
  aside?: Space;
  /** What its terminal runs now. */
  taken?: Card;
  held: Held | null;
};

export type Route = { terminal?: string; session?: string };

/** An Agent on its way up in `c` to go on with `session`. */
const comingBack = (c: Card | undefined, session: string) =>
  !!c && !c.session && c.launch?.session === session && (c.launch.state === 'starting' || c.launch.state === 'late');

/**
 * `saved`: the conversation this phone last read in the terminal, for a link to one that has
 * since closed. `writing`: words for the held conversation are still unsent in its box.
 */
export function chatTarget(m: Machine | undefined, route: Route, before: Held | null, saved: string | null, writing: boolean, readSession: string | null): Target {
  // The pre-open list may contain a stale conversation in this terminal, or none at all.
  if (!before && route.terminal && m?.opening?.includes(route.terminal)) {
    return { state: 'opening', terminal: route.terminal, session: null, held: null };
  }
  const cards = m?.cards ?? [];
  const online = m?.status === 'online';
  // When both are given, the terminal is a hint. After a move, /clear belongs to the new one.
  const terminal = route.session && route.terminal && before ? before.terminal : route.terminal;
  const at = terminal ? cards.find((c) => c.id === terminal) : undefined;
  let held = before;
  if (!held) {
    const kept = saved && online && (!at || (!at.session && !at.agent && !at.launch && m?.others?.some((o) => o.session === saved))) ? saved : null;
    const session = route.session ?? at?.session ?? at?.launch?.session ?? kept;
    if (session) held = { session, terminal: route.terminal ?? '', ended: false };
  }
  const live = (card: Card | undefined, session: string | null | undefined, next: Held | null): Target =>
    ({ state: 'live', terminal: card?.id ?? route.terminal ?? '', card, pane: card, session, held: next });
  const on = (card: Card, session: string): Target => {
    const same = held?.session === session && held.card === card && !held.ended;
    return live(card, session, same ? held : { session, terminal: card.id, card, home: card.home ?? card.space, ended: false });
  };
  if (!held) {
    if (at) return live(at, at.session ?? null, null);
    if (!online) return live(undefined, undefined, null);
    return { state: 'closed', terminal: route.terminal ?? '', session: null, held: null };
  }
  const { session } = held;
  // Wherever it runs now: a conversation picked back up is in another terminal.
  const running = (at?.session === session ? at : undefined) ?? cards.find((c) => c.session === session);
  // A cached card can name the chosen chat, but cannot establish a /clear before the first live list.
  const cachedOnly = !online && !!route.terminal && !held.card;
  if (running && cachedOnly && route.session) return live(running, session, held);
  if (running) return on(running, session);
  if (comingBack(at, session)) return live(at, session, held);
  // `/clear` or a new Agent with nothing in between: the page follows the terminal, as the
  // computer's pane does, unless this one had ended here or has words waiting to be sent.
  // A card alone cannot confirm that the chat picked by name has opened.
  const openingChosen = route.session === session && readSession !== session;
  if (at?.session && !held.ended && held.card && !writing && !openingChosen) return on(at, at.session);
  const other = m?.others?.find((o) => o.session === session);
  const home = other?.space ?? held.home;
  const gone = held.ended && held.home === home ? held : { ...held, home, ended: true };
  const rest = { terminal: held.terminal, session, other, taken: at?.session ? at : undefined, pane: at && !at.session ? at : undefined };
  const aside = home && !at && !other ? m?.quietSpaces?.find((s) => s.id === home) : undefined;
  if (aside) return { ...rest, state: 'aside', aside, held };
  // Read what is kept, but never use another conversation's cached card for the chosen one.
  if (cachedOnly && !other && !held.ended && !(route.session && rest.taken)) return live(at, session, held);
  return { ...rest, held: gone, state: 'ended' };
}
