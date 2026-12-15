// Keeps the conversation sheet's permission row in sync with the live CLI mode (2026-11-18
// real-device finding L71: after approving a plan, Claude returned to manual mode on screen
// while the card still lagged on 「只做计划」). Auto-retires as soon as the server card or
// turn moves on so a local reading can never stick.
import { useCallback, useEffect, useRef, useState } from 'react';
import { controlRemote } from '@/remote/agentControl';
import type { Card } from '@/remote/hub';
import {
  canProbeLivePermission,
  currentMode,
  type LivePermission,
  type ModeOption,
  type ModeOptions,
  resolvePermission,
} from './modes';

export function useLivePermission({
  machine,
  terminal,
  card,
  online,
  session,
  forTurn,
  canSetMode,
}: {
  machine: string;
  terminal: string;
  card: Card | undefined;
  online: boolean;
  session: string | null;
  forTurn: string;
  canSetMode: boolean;
}) {
  const [live, setLive] = useState<LivePermission | null>(null);
  const cardPerm = card?.permission ?? null;
  const cardFull = card?.permission_full ?? null;
  const scopeRef = useRef({ machine, terminal, session, forTurn, cardPerm, cardFull });
  scopeRef.current = { machine, terminal, session, forTurn, cardPerm, cardFull };
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const sync = useCallback((option: ModeOption) => {
    const s = scopeRef.current;
    if (!s.session) return;
    const full = typeof option.full === 'boolean' ? option.full : null;
    if (option.label === s.cardPerm && full === s.cardFull) {
      setLive(null);
      return;
    }
    setLive({
      session: s.session,
      forTurn: s.forTurn,
      cardPermission: s.cardPerm,
      cardPermissionFull: s.cardFull,
      label: option.label,
      full,
    });
  }, []);

  const probe = useCallback(() => {
    if (!session || !canProbeLivePermission(card, online, canSetMode)) return;
    const r = controlRemote(machine);
    if (!r) return;
    const captured = { machine, terminal, session, forTurn, cardPerm, cardFull };
    void r
      .request<ModeOptions>('modes', { terminal, session, turn: forTurn, kind: 'permission' })
      .then((got) => {
        if (!mounted.current) return;
        const now = scopeRef.current;
        if (
          now.machine !== captured.machine
          || now.terminal !== captured.terminal
          || now.session !== captured.session
          || now.forTurn !== captured.forTurn
          || now.cardPerm !== captured.cardPerm
          || now.cardFull !== captured.cardFull
        ) {
          return;
        }
        const cur = currentMode(got);
        if (cur) sync(cur);
      })
      .catch(() => undefined);
  }, [machine, terminal, card, online, session, forTurn, canSetMode, cardPerm, cardFull, sync]);

  const resolved = resolvePermission(card, live, session, forTurn);
  return { ...resolved, sync, probe };
}
