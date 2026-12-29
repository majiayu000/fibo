// Words in the messages the computers have saved, for the search page. Each computer searches its
// own; one answers without waiting for another. A computer is asked one thing at a time, and an
// answer to words since changed is dropped, so typing never piles up searches there.
import type { Found, Match } from './types';

/** Typing waits this long before anything is asked. */
export const DEBOUNCE_MS = 300;
/** As the computer takes (`LONGEST_QUERY`). */
export const LONGEST_QUERY = 200;

export type Place = {
  status: 'searching' | 'done' | 'failed';
  hits: Match[];
  next: string | null;
  error: string;
};

/** One Latin letter is in nearly every message; one Chinese character says something. */
export const worthAsking = (query: string) => {
  const q = query.trim();
  return q.length > 1 || (q.length === 1 && q.charCodeAt(0) > 127);
};

type Ask = (computer: string, fields: { query: string; space_name?: string; before?: string }) => Promise<Found>;

export class MessageSearch {
  query = '';
  private space: string | null = null;
  private places = new Map<string, Place>();
  private asking = new Set<string>();
  private timer: ReturnType<typeof setTimeout> | null = null;

  constructor(private ask: Ask, private changed: () => void, private delayMs = DEBOUNCE_MS) {}

  /** A render can already show another chip before the effect calls set. */
  place(computer: string, query: string, space: string | null = null): Place | undefined {
    return query.trim() === this.query && space === this.space ? this.places.get(computer) : undefined;
  }

  /** The words now typed, and the computers that can search. Words to nobody clear the rest. */
  set(text: string, computers: string[], space: string | null = null) {
    const query = worthAsking(text) ? text.trim() : '';
    if (query !== this.query || space !== this.space) {
      this.places.clear();
      this.query = query;
      this.space = space;
    }
    for (const c of this.places.keys()) if (!computers.includes(c)) this.places.delete(c);
    const fresh = query ? computers.filter((c) => !this.places.has(c)) : [];
    for (const c of fresh) this.places.set(c, { status: 'searching', hits: [], next: null, error: '' });
    if (fresh.length || !query) this.disarm();
    if (fresh.length) {
      this.timer = setTimeout(() => {
        this.timer = null;
        for (const c of this.places.keys()) void this.run(c);
      }, this.delayMs);
    }
    this.changed();
  }

  /** The next older page, or the one that failed again. */
  more(computer: string) {
    const place = this.places.get(computer);
    if (!place || place.status === 'searching' || (place.status === 'done' && !place.next)) return;
    this.put(computer, { ...place, status: 'searching', error: '' });
    void this.run(computer);
  }

  stop() {
    this.query = '';
    this.space = null;
    this.places.clear();
    this.disarm();
  }

  private disarm() {
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
  }

  private put(computer: string, place: Place) {
    this.places.set(computer, place);
    this.changed();
  }

  private async run(computer: string) {
    const place = this.places.get(computer);
    if (place?.status !== 'searching' || this.asking.has(computer)) return;
    this.asking.add(computer);
    let answer: Place;
    try {
      const found = await this.ask(computer, {
        query: this.query,
        ...(this.space !== null && { space_name: this.space }),
        ...(place.next && { before: place.next }),
      });
      answer = { status: 'done', hits: [...place.hits, ...found.matches], next: found.next ?? null, error: '' };
    } catch (e) {
      answer = { ...place, status: 'failed', error: (e as Error).message };
    }
    this.asking.delete(computer);
    if (this.places.get(computer) === place) this.put(computer, answer);
    // Its place was replaced while it answered: other words, chip or connection. The timer
    // asks for those, unless it already came by and found this one still busy.
    else if (!this.timer) void this.run(computer);
  }
}
