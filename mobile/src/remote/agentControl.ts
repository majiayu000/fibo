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

export function writeAgentControl<T = unknown>(
  machine: string,
  op: 'stop' | 'sendnow' | 'setmode',
  fields: ControlTarget & { terminal: string } & Record<string, unknown>,
): Promise<T> {
  // An older host would ignore the target fields. Check its hello on every retry.
  return write<T>(machine, op, fields, { capability: 'agentcontrol' });
}
