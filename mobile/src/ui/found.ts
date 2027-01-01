// What a found message shows and where it leads, apart from how it is drawn.
import type { Machine, Match } from '../remote/types';
import { chatParams } from './others';

/** The current card knows where the conversation runs better than a minutes-old hit. */
export function chatOf(m: Pick<Machine, 'id' | 'cards'>, hit: Match) {
  const card = m.cards.find((c) => c.session === hit.session);
  return card ? chatParams(m.id, card) : { machine: m.id, session: hit.session };
}

/** The text cut where it holds the words, for them to stand out. */
export function pieces(text: string, query: string, highlights?: Match['highlights']) {
  if (highlights) {
    const parts = [];
    let at = 0;
    for (const [start, end] of highlights) {
      if (start > at) parts.push({ text: text.slice(at, start), on: false });
      parts.push({ text: text.slice(start, end), on: true });
      at = end;
    }
    if (at < text.length) parts.push({ text: text.slice(at), on: false });
    return parts;
  }
  // Older computers send only the passage.
  const words = query.trim().replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  if (!words) return [{ text, on: false }];
  // The captured words come at every odd place.
  return text.split(new RegExp(`(${words})`, 'gi')).map((part, n) => ({ text: part, on: n % 2 === 1 })).filter((p) => p.text);
}
