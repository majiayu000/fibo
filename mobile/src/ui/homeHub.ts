// What of the paired computers the home screen draws. A field it shows and this does not
// compare stays on screen as it was: add it here with the component that reads it.
import type { HubState } from '../remote/hub';
import type { Machine } from '../remote/types';

function sameHomeMachine(a: Machine, b: Machine): boolean {
  if (a === b) return true;
  return (
    a.id === b.id &&
    a.name === b.name &&
    a.status === b.status &&
    a.error === b.error &&
    a.role === b.role &&
    a.link === b.link &&
    a.ops === b.ops &&
    a.cards === b.cards &&
    a.others === b.others &&
    a.othersMore === b.othersMore &&
    a.spaces === b.spaces &&
    a.spaceDirs === b.spaceDirs &&
    a.spaceList === b.spaceList &&
    a.quietSpaces === b.quietSpaces &&
    a.agentNames === b.agentNames &&
    a.warnings === b.warnings &&
    a.os === b.os &&
    a.seen === b.seen
  );
}

/** Ignores todos-only and appVersion-only updates that the home screen never renders. */
export function sameHomeHub(a: HubState, b: HubState): boolean {
  if (a === b) return true;
  if (a.loaded !== b.loaded || a.machines.length !== b.machines.length) return false;
  for (let i = 0; i < a.machines.length; i++) {
    if (!sameHomeMachine(a.machines[i], b.machines[i])) return false;
  }
  return true;
}
