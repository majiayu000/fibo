import { getMachine, remote, supports, write } from './hub';

export type ControlTarget = { session: string; turn: string };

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
