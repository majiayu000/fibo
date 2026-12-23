// The real hook over a hand-driven React: state kept between draws, effects run when their
// dependencies change.
import { mock } from 'bun:test';

const React = await import('react');
let state: unknown = null;
let deps: string | undefined;
let leave: void | (() => void);
mock.module('react', () => ({
  ...React,
  useState: () => [state, (v: unknown) => { state = v; }],
  useEffect: (run: () => void | (() => void), next: unknown[]) => {
    const now = JSON.stringify(next);
    if (now === deps) return;
    if (leave) leave();
    deps = now;
    leave = run();
  },
}));
let reply: () => Promise<unknown> = async () => ({});
let asked = 0;
mock.module('../../src/remote/hub', () => ({
  supports: (m: { ops: string[] } | undefined, op: string) => !!m?.ops.includes(op),
  remote: () => ({ request: () => { asked++; return reply(); } }),
}));
const { useAgentChoices } = await import('../../src/remote/useAgentChoices');
const { LEGACY } = await import('../../src/ui/agentPick');

const machine = (id: string, status: string, ops: string[]) => ({ id, status, ops, link: { device: 'pair' } });
/** What the page shows once the asking settles. */
const see = async (m: object | undefined) => {
  useAgentChoices(m as never);
  await Bun.sleep(0);
  const { choices, failed } = useAgentChoices(m as never);
  return [choices === LEGACY ? 'the two' : choices && choices.agents.map((a) => a.id).join(), failed];
};
const answer = { default: 'grok', agents: [{ id: 'grok' }, { id: 'pi' }] };
const seen: Record<string, unknown> = {};
seen.old = await see(machine('old', 'online', ['open']));
seen.oldAsked = asked;
seen.offline = await see(machine('mac', 'offline', ['open', 'agents']));
seen.offlineAsked = asked;
reply = async () => { throw new Error('timeout'); };
seen.failed = await see(machine('mac', 'online', ['open', 'agents']));
seen.dropped = await see(machine('mac', 'offline', ['open', 'agents']));
reply = async () => answer;
seen.back = await see(machine('mac', 'online', ['open', 'agents']));
seen.other = await see(machine('two', 'offline', ['open', 'agents']));
reply = async () => { throw new Error('timeout'); };
seen.known = await see(machine('mac', 'online', ['open', 'agents']));
console.log(JSON.stringify(seen));
