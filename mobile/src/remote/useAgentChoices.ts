// The Agents a computer can start, asked when the new-task page shows it. The computer runs its
// login shell to tell which are installed, about a second, so the last answer shows meanwhile.
import { useEffect, useState } from 'react';
import { LEGACY } from '../ui/agentPick';
import { type Machine, remote, supports } from './hub';
import type { AgentChoices } from './types';

const known = new Map<string, AgentChoices>();

/** `choices` is null until the first answer. `failed`: it could not be read, so the two there always were. */
export function useAgentChoices(m: Machine | undefined): { choices: AgentChoices | null; failed: boolean } {
  const id = m?.id;
  const can = supports(m, 'agents');
  // Asked again when it comes back.
  const asks = can && m?.status === 'online';
  // A new pairing may be another host behind the same machine id.
  const key = m ? JSON.stringify([m.id, m.link.device]) : '';
  const [answered, setAnswered] = useState<{ key: string; choices: AgentChoices | null } | null>(null);
  useEffect(() => {
    const r = id && asks ? remote(id) : null;
    if (!r) return;
    let live = true;
    r.request<AgentChoices>('agents')
      .then((got) => {
        if (!Array.isArray(got?.agents)) throw new Error('invalid agents response');
        known.set(key, got);
        if (live) setAnswered({ key, choices: got });
      })
      .catch(() => live && setAnswered({ key, choices: known.get(key) ?? null }));
    return () => {
      live = false;
    };
  }, [id, asks, key]);
  const choices = (answered?.key === key ? answered.choices : null) ?? known.get(key);
  if (choices) return { choices, failed: false };
  if (!can) return { choices: LEGACY, failed: false };
  return answered?.key === key ? { choices: LEGACY, failed: true } : { choices: null, failed: false };
}
