// What a conversation page says under its last message besides the messages: the error a failed
// turn ended on, what wakes or outlived a stopped one, and its subagents. Every word of a state
// is the computer's; this only picks which of them to show. Pure, so tests run it alone.
import type { Card, Subagent } from '../remote/types';

export type ChatFacts = {
  error: string;
  /** What will wake it, or what it left running. */
  line: string;
  subagents: { line: string; live: boolean; list: Subagent[] } | null;
};

/** 在跑 says its `doing` in the running line above, 出错了 its phrase beside the title. */
const SAYS_DOING = ['background', 'review', 'paused'];

/** What still runs first, longest first; then what did not finish, then the last to end. */
function ordered(list: Subagent[], live: boolean): Subagent[] {
  const group = (s: Subagent) => (live && s.ended == null ? 0 : s.stopped ? 1 : 2);
  return [...list].sort((a, b) =>
    group(a) - group(b) || (group(a) === 0 ? a.started - b.started : (b.ended ?? 0) - (a.ended ?? 0)));
}

/** null when there is nothing to say, so the list keeps no gap for it. */
export function chatFacts(card: Card | undefined, online: boolean): ChatFacts | null {
  if (!card) return null;
  const status = card.status ?? '';
  // An error does not change with the computer away; what runs there may have.
  const error = status === 'error' ? (card.error ?? '').trim() : '';
  const line = online && SAYS_DOING.includes(status) ? card.doing ?? '' : '';
  const list = card.subagents ?? [];
  const live = status === 'running' || status === 'background';
  // A workflow has its own line already; alone it needs no list as well.
  const subagents = online && card.subagents_line && list.some((s) => !s.workflow)
    ? { line: card.subagents_line, live, list: ordered(list, live) }
    : null;
  return error || line || subagents ? { error, line, subagents } : null;
}

/** How long one ran, ms; one left unfinished by a session that ended has no end to count to. */
export function ranFor(s: Subagent, live: boolean, now: number): number | undefined {
  const end = s.ended ?? (live ? now : undefined);
  return end === undefined ? undefined : Math.max(0, end - s.started) * 1000;
}
