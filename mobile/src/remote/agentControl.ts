import { getMachine, remote, supports } from './hub';
import { named } from './named';

export type ControlTarget = { session: string; turn: string };

export function controlRemote(machine: string) {
  if (!supports(getMachine(machine), 'agentcontrol')) return null;
  return remote(machine);
}

export function writeAgentControl(
  machine: string,
  op: 'stop' | 'sendnow' | 'setmode',
  fields: ControlTarget & { terminal: string } & Record<string, unknown>,
) {
  // An older host would ignore the target fields. Check its hello on every retry.
  return named(() => controlRemote(machine) ?? undefined, op, fields);
}
