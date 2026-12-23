// What a found message shows and where it leads, apart from how it is drawn.
import type { Machine, Match } from '../remote/types';

/** Its terminal while that still shows this conversation, else the conversation by itself: the
 *  card knows better than the answer, which may be minutes old. */
export function chatOf(m: Pick<Machine, 'id' | 'cards'>, hit: Match): { machine: string; terminal: string } | { machine: string; session: string } {
  const card = m.cards.find((c) => c.session === hit.session);
  return card ? { machine: m.id, terminal: card.id } : { machine: m.id, session: hit.session };
}

/** The text cut where it holds the words, for them to stand out. */
export function pieces(text: string, query: string): { text: string; on: boolean }[] {
  const words = query.trim().replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  if (!words) return [{ text, on: false }];
  // The captured words come at every odd place.
  return text.split(new RegExp(`(${words})`, 'gi')).map((part, n) => ({ text: part, on: n % 2 === 1 })).filter((p) => p.text);
}
