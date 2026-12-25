// Isolated by router-relaunch.test.ts: expo-router's own binding of `router`, with two roots, in
// the order Android rebuilds the page: the new one mounts, then the old one unmounts.
import { mock } from 'bun:test';
import { rn } from '../rn';

(globalThis as { __DEV__?: boolean }).__DEV__ = false;
let effects: (() => void | (() => void))[] = [];
let pushes: string[] = [];
let root = '';
const React = await import('react');
mock.module('react', () => ({
  ...React,
  use: () => null,
  useRef: (current: unknown) => ({ current }),
  useMemo: (make: () => unknown) => make(),
  useTransition: () => [false, () => {}],
  useState: (first: unknown) => {
    const at = root;
    return [typeof first === 'function' ? (first as () => unknown)() : first, () => pushes.push(at)];
  },
  useInsertionEffect: (run: () => void) => run(),
  useLayoutEffect: (run: () => void) => effects.push(run),
  useEffect: (run: () => void) => effects.push(run),
}));
mock.module('react-native', () => rn());
const at = '../../node_modules/expo-router/build/global-state';
const { RoutingQueueProvider, ImperativeRoutingQueueBridge } = await import(`${at}/routingQueueContext.js`);
const { router } = await import(`${at}/router.js`);

/** A root drawn, not yet bound: `bind` runs its layout effect and gives back its cleanup. */
function draw(name: string) {
  root = name;
  const queue = RoutingQueueProvider({ children: null }).props.value;
  effects = [];
  ImperativeRoutingQueueBridge({ ...queue, queue });
  const [effect] = effects;
  return { bind: () => effect() ?? (() => {}) };
}
/** Which root a tap on a row reaches. */
function tap() {
  pushes = [];
  try {
    router.push('/chat');
  } catch (e) {
    return (e as Error).message;
  }
  return pushes.join();
}

const first = draw('old').bind();
const before = tap();
const second = draw('new').bind();
const both = tap();
first();
const relaunched = tap();
second();
const closed = tap();

// The old root can still be reading its first link when the new one is up, and bind after it.
const slow = draw('old');
const quick = draw('new').bind();
const late = slow.bind();
const lateBound = tap();
late();
const lateGone = tap();
quick();
console.log(JSON.stringify({ before, both, relaunched, closed, lateBound, lateGone }));
