// What a found message shows and where it leads, apart from how it is drawn.
import type { Machine, Match } from '../remote/types';
import { chatParams } from './others';

/** The current card knows where the conversation runs better than a minutes-old hit. */
export function chatOf(m: Pick<Machine, 'id' | 'cards'>, hit: Match) {
  const card = m.cards.find((c) => c.session === hit.session);
  return card ? chatParams(m.id, card) : { machine: m.id, session: hit.session };
}

/** The text cut where it holds the words, for them to stand out. */
export function pieces(text: string, query: string): { text: string; on: boolean }[] {
  const words = query.trim().replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  if (!words) return [{ text, on: false }];
  // The captured words come at every odd place.
  return text.split(new RegExp(`(${words})`, 'gi')).map((part, n) => ({ text: part, on: n % 2 === 1 })).filter((p) => p.text);
}
