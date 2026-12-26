// Chat cursors are byte offsets within one indexed history, not immutable message IDs.
export type HistoryMessage = { seq: number; at: number; role: string; text: string };
export type HistoryPage<T> = {
  session: string; generation: string; messages: T[]; more: boolean; partial?: boolean;
  /** Where turns in this page were stopped; absent from hosts before 12-24. */
  stops?: Stop[];
};
export type Tools = { commands?: number; files?: { path: string; added: number; removed: number }[]; took?: number; calls?: number };
/** A turn stopped before it was done, with what it did since the Agent last spoke. */
export type Stop = { seq: number; at: number; label: string; tools: Tools };

/** A page's messages with its stops in their places: a stop's `seq` is a place in the log like
 *  a message's, so it pages, merges and is kept like one. */
export function pageLines<T extends { seq: number }>(page: Pick<HistoryPage<T>, 'messages' | 'stops'>): T[] {
  if (!page.stops?.length) return page.messages;
  const stops = page.stops.map(({ seq, at, label, tools }) => ({ seq, at, role: 'stop', text: label, tools }) as unknown as T);
  return [...page.messages, ...stops].sort((a, b) => a.seq - b.seq);
}

export async function readChatPage<T extends { seq: number }>(
  fetch: (fields: Record<string, unknown>) => Promise<HistoryPage<T>>,
  fields: Record<string, unknown>,
  generation: string | null,
): Promise<HistoryPage<T> & { reset: boolean }> {
  let page = await fetch(fields);
  const reset = generation !== null && generation !== page.generation;
  if (reset && (fields.after !== undefined || fields.before !== undefined)) {
    // The old cursor may hide a corrected reply or a deletion, including an empty result.
    page = await fetch({ session: page.session, limit: 50, ...(fields.tools ? { tools: true } : {}) });
  }
  return { ...page, messages: pageLines(page), reset };
}

export function mergeChat<T extends HistoryMessage>(have: T[], got: T[], reset = false): T[] {
  if (reset) return got;
  const seen = new Set(have.map(m => m.seq));
  const fresh = got.filter(m => {
    if (seen.has(m.seq)) return false;
    seen.add(m.seq);
    return true;
  });
  return fresh.length ? [...have, ...fresh].sort((a, b) => a.seq - b.seq) : have;
}

/** One timer and one read per mounted chat. A return to the same chat should not wait
 *  for the next tick. A mount or reconnect already has its own first-page read. */
export class ChatPoll {
  private paused: string | null = null;
  private flight?: Promise<void>;

  watch(focused: boolean, session: string | null, read: (session: string, current: () => boolean) => Promise<void>) {
    const back = this.paused === session;
    this.paused = focused ? null : session;
    if (!focused || !session) return;
    let live = true;
    const tick = () => {
      if (!live || this.flight) return;
      this.flight = read(session, () => live)
        .catch(() => {}) // The next tick or the reconnect tries again.
        .finally(() => { this.flight = undefined; });
    };
    if (back) {
      // An answer to the previous visit will be discarded. Ask again as soon as it finishes.
      if (this.flight) void this.flight.then(tick);
      else tick();
    }
    const timer = setInterval(tick, 2000);
    return () => { live = false; clearInterval(timer); };
  }
}
