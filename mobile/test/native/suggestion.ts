// Isolated hook test for useSuggestion polling re-entrancy guard and unmount cancellation.
import assert from 'node:assert/strict';
import { mock } from 'bun:test';
import { rn } from '../rn';

type Cleanup = () => void;
const cleanups: Cleanup[] = [];
const texts: (string | null)[] = [];
let unmounted = false;

const React = await import('react');
mock.module('react', () => ({
  ...React,
  useState<T>(initial: T) {
    let val = initial;
    return [
      val,
      (next: T) => {
        if (unmounted) throw new Error('setState called after unmount');
        val = next;
        texts.push(val as string | null);
      },
    ] as const;
  },
  useEffect(effect: () => void | Cleanup) {
    const cleanup = effect();
    if (typeof cleanup === 'function') cleanups.push(cleanup);
  },
}));
mock.module('react-native', () => rn());
mock.module('expo-router', () => ({ useIsFocused: () => true }));
mock.module('../../src/store/suggestions', () => ({
  suggestionStats: { set: () => undefined },
}));

const pending: ReturnType<typeof Promise.withResolvers<{ session: string; text: string | null }>>[] = [];
let calls = 0;
mock.module('../../src/remote/hub', () => ({
  remote: () => ({
    request: (_op: string) => {
      calls++;
      const d = Promise.withResolvers<{ session: string; text: string | null }>();
      pending.push(d);
      return d.promise;
    },
  }),
}));

const intervals: (() => void)[] = [];
const realSetInterval = globalThis.setInterval;
const realClearInterval = globalThis.clearInterval;
globalThis.setInterval = ((fn: () => void) => {
  intervals.push(fn);
  return intervals.length as unknown as ReturnType<typeof setInterval>;
}) as typeof setInterval;
globalThis.clearInterval = (() => undefined) as typeof clearInterval;

const { useSuggestion } = await import('../../src/remote/useSuggestion');

try {
  useSuggestion('m1', 't1', 's1', 'turn-1');
  assert.equal(calls, 1, 'initial suggestion poll fires once');
  assert.equal(intervals.length, 1, 'polling interval registered');

  // Slow response: multiple interval ticks must NOT overlap concurrent requests.
  intervals[0]();
  intervals[0]();
  intervals[0]();
  assert.equal(calls, 1, 'in-flight guard blocks overlapping suggestion requests');

  // Once the first request resolves, the next tick starts a fresh request.
  pending[0].resolve({ session: 's1', text: 'run tests' });
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(texts.at(-1), 'run tests');

  intervals[0]();
  assert.equal(calls, 2, 'next tick proceeds once previous request finishes');

  // Unmounting ignores late responses without writing state.
  unmounted = true;
  for (const c of cleanups) c();
  pending[1].resolve({ session: 's1', text: 'late suggestion' });
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(texts.at(-1), 'run tests', 'late response ignored after unmount');

  console.log('ok');
} finally {
  globalThis.setInterval = realSetInterval;
  globalThis.clearInterval = realClearInterval;
}
