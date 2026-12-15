import { tr } from '../i18n';
import { type Card, getMachine, remote, supports, write } from './hub';

export type ControlTarget = { session: string; turn: string };

/** The identity of the wait shown on this card. An unreported turn is
 * represented by the empty string on the wire. */
export function approvalScope(card: Card | undefined) {
  return [card?.session, card?.turn ?? '', card?.wait_instance] as const;
}

export function controlRemote(machine: string) {
  if (!supports(getMachine(machine), 'agentcontrol')) return null;
  return remote(machine);
}

/** A bridge that knows only "turn" must reject this request. It cannot
 * verify the run when the same conversation resumes the same turn. */
export async function stopTurn(machine: string, device: string | undefined, card: Card) {
  const { id: terminal, session, turn: running_turn, run } = card;
  const m = getMachine(machine);
  if (!device || !run || !session || !running_turn || !m || m.link.device !== device
    || !supports(m, 'agentcontrol') || !supports(m, 'stop')) {
    throw new Error(tr('无法确认原来的 Agent 和轮次，请刷新后再操作'));
  }
  return write<{ closed_background?: boolean }>(machine, 'stop',
    { terminal, session, running_turn, run }, { device, capability: 'agentcontrol' });
}

export function writeAgentControl<T = unknown>(
  machine: string,
  op: 'sendnow' | 'setmode',
  fields: ControlTarget & { terminal: string } & Record<string, unknown>,
): Promise<T> {
  // An older host would ignore the target fields. Check its hello on every retry.
  return write<T>(machine, op, fields, { capability: 'agentcontrol' });
}
