// The search page's `MessageSearch`: asks every connected computer that can search, and again one
// that comes back.
import { useEffect, useMemo, useState } from 'react';
import { type Machine, remote, supports, useHub } from './hub';
import { MessageSearch } from './messageSearch';
import type { Found } from './types';

/** Reading through years of messages may take a while; the link must not count as dead for it. */
const TIMEOUT_MS = 60_000;

/** A new pairing is another computer to ask, though it keeps the id. */
const keyOf = (m: Machine) => JSON.stringify([m.id, m.link.device]);

export function useMessageSearch(query: string, space: string | null) {
  const { machines } = useHub();
  const [, redraw] = useState(0);
  const search = useMemo(
    () => new MessageSearch(
      (computer, fields) => {
        const r = remote((JSON.parse(computer) as string[])[0]);
        return r ? r.request<Found>('search', fields, TIMEOUT_MS) : Promise.reject(new Error(''));
      },
      () => redraw((n) => n + 1),
    ),
    [],
  );
  const able = JSON.stringify(machines.filter((m) => supports(m, 'search')).map(keyOf));
  useEffect(() => search.set(query, JSON.parse(able) as string[], space), [search, query, able, space]);
  useEffect(() => () => search.stop(), [search]);
  return {
    place: (m: Machine) => search.place(keyOf(m), query, space),
    more: (m: Machine) => search.more(keyOf(m)),
  };
}
