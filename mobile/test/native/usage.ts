// The real tile with one screen's hooks, fake usage replies and a one-shot timer.
// Run separately so the module and timer mocks never reach another test.
import { mock } from 'bun:test';
import type { ReactElement } from 'react';
import type { Machine } from '../../src/remote/hub';
import { rn } from '../rn';

let value: unknown = null;
let start!: () => () => void;
const React = await import('react');
mock.module('react', () => ({
  ...React,
  useState: () => [value, (v: unknown) => { value = v; }],
  useEffect: (run: typeof start) => { start = run; },
}));
mock.module('react-native', () => rn({ View: 'view', Text: 'text', StyleSheet: { create: (s: unknown) => s } }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}) }));
mock.module('../../src/ui/kit', () => ({ Wide: 'button' }));

const LocalDate = Date;
const originals = { Date, setTimeout, clearTimeout };
let day = 1;
const replies = [
  { partial: true, agents: [] },
  { partial: true, agents: [{ agent: 'test', tokens: 1200, cached: 40 }] },
  null, null,
  { partial: false, agents: [] },
  // The synthetic completed read in fibo-host/tests/remote_v2_gaps.rs.
  { partial: false, agents: [
    { agent: 'claude', agent_name: 'Claude Code', tokens: 16, cached: 200 },
    { agent: 'codex', agent_name: 'Codex', tokens: 30, cached: 30 },
  ] },
];
let calls = 0;
const source = {
  request: async (op: string, { since }: { since: number }) => {
    if (op !== 'usage' || since !== new LocalDate(2026, 0, day).getTime() / 1000) throw new Error('unexpected request');
    const reply = replies[calls++];
    if (!reply) throw new Error('read failed');
    return { ...reply, since };
  },
};
let current: typeof source | null = source;
mock.module('../../src/remote/hub', () => ({ supports: () => true, remote: () => current }));
const { TodayTokens } = await import('../../src/ui/usage');
const { setLanguage } = await import('../../src/i18n');
setLanguage('en');

type Timer = { run: () => void; ms: number };
const clock: { next?: Timer } = {};
Object.assign(globalThis, {
  Date: class extends LocalDate { constructor() { super(2026, 0, day, 12); } },
  setTimeout: (run: () => void, ms: number) => {
    if (clock.next) throw new Error('two live timers');
    const timer = { run, ms };
    clock.next = timer;
    return timer;
  },
  clearTimeout: (t: Timer) => { if (clock.next === t) clock.next = undefined; },
});
function tick() {
  const timer = clock.next;
  clock.next = undefined;
  timer?.run();
}
function words(node: unknown): string[] {
  if (typeof node === 'string') return [node];
  if (Array.isArray(node)) return node.flatMap(words);
  const props = (node as ReactElement<{ children?: unknown; label?: string }> | null)?.props;
  return props ? words(props.label ?? props.children) : [];
}

type Tile = ReactElement<{ onPress?: () => void; disabled?: boolean }> | null;
const render = () => TodayTokens({ m: { id: 'test' } as Machine }) as Tile;
render();
const stop = start();
const steps = [];
for (let i = 0; i < replies.length; i++) {
  await new Promise<void>((resolve) => setImmediate(() => resolve()));
  const tile = render();
  steps.push([calls, words(tile), clock.next?.ms ?? null]);
  if (i === replies.length - 1) break;
  if (clock.next) tick();
  else {
    day++;
    tile?.props.onPress?.();
    tile?.props.onPress?.(); // a rapid second tap must not start another request
    const pending = render();
    steps.push([calls, words(pending), pending?.props.disabled]);
  }
}
const stale = clock.next?.run;
day++;
const rollover = words(render());
day--;
current = null;
const detached = words(render());
stale?.(); // the source changed just before effect cleanup
stop();
current = source;
stale?.(); // an already dispatched callback after cleanup
Object.assign(globalThis, originals);
console.log(JSON.stringify({ steps, rollover, detached, stopped: !clock.next, calls }));
