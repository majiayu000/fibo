// Fine-grained hub subscriptions built on React 19's `useSyncExternalStore`.
// Screens select only the slice they render, keeping a stable cached snapshot so unrelated
// machine or card updates do not re-render unaffected views.
import { useCallback, useEffect, useMemo, useRef, useSyncExternalStore } from 'react';
import { deepEqual } from './equal';
import { type Card, type HubState, type Machine, getHubState, subscribeHub } from './hub';

export type Equality<T> = (a: T, b: T) => boolean;

/** Shallow structural equality for primitives, arrays, and plain objects. */
export function shallowEqual<T>(a: T, b: T): boolean {
  if (Object.is(a, b)) return true;
  if (a == null || b == null || typeof a !== 'object' || typeof b !== 'object') return false;
  if (Array.isArray(a) || Array.isArray(b)) {
    if (!Array.isArray(a) || !Array.isArray(b) || a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) {
      if (!Object.is(a[i], b[i])) return false;
    }
    return true;
  }
  const objA = a as Record<string, unknown>;
  const objB = b as Record<string, unknown>;
  const keysA = Object.keys(objA);
  const keysB = Object.keys(objB);
  if (keysA.length !== keysB.length) return false;
  for (const key of keysA) {
    if (!Object.prototype.hasOwnProperty.call(objB, key) || !Object.is(objA[key], objB[key])) return false;
  }
  return true;
}

export { deepEqual };

export type SelectorStore<T> = {
  getSnapshot: () => T;
  subscribe: (listener: () => void) => () => void;
};

type CommittedValue<T> = { hasValue: boolean; value: T };

/**
 * Wraps an external store with a memoized selector and equality check.
 * - `getSnapshot()` returns the exact same reference across repeated reads while the selected
 *   slice stays equal under `equal`, satisfying React 19 `useSyncExternalStore` stability.
 * - `subscribe(listener)` invokes `listener` only when `!equal(prev, next)`.
 */
export function createSelectorStore<S, T>(
  read: () => S,
  listen: (listener: () => void) => () => void,
  selector: (state: S) => T,
  equal: Equality<T> = Object.is,
  committed?: () => CommittedValue<T>,
): SelectorStore<T> {
  let hasMemo = false;
  let memoState: S;
  let memoValue: T;

  const evaluate = (): { value: T; changed: boolean } => {
    const nextState = read();
    if (hasMemo && Object.is(memoState, nextState)) {
      return { value: memoValue, changed: false };
    }
    const nextValue = selector(nextState);
    if (hasMemo) {
      if (equal(memoValue, nextValue)) {
        memoState = nextState;
        return { value: memoValue, changed: false };
      }
      memoState = nextState;
      memoValue = nextValue;
      return { value: memoValue, changed: true };
    }
    const prior = committed?.();
    if (prior?.hasValue && equal(prior.value, nextValue)) {
      hasMemo = true;
      memoState = nextState;
      memoValue = prior.value;
      return { value: memoValue, changed: false };
    }
    hasMemo = true;
    memoState = nextState;
    memoValue = nextValue;
    return { value: memoValue, changed: true };
  };

  const getSnapshot = (): T => evaluate().value;

  const subscribe = (listener: () => void): (() => void) => {
    evaluate();
    return listen(() => {
      if (evaluate().changed) listener();
    });
  };

  return { getSnapshot, subscribe };
}

/** Creates a change-filtered selector store backed by the global hub. */
export function createHubSelector<T>(
  selector: (state: HubState) => T,
  equal: Equality<T> = Object.is,
): SelectorStore<T> {
  return createSelectorStore(getHubState, subscribeHub, selector, equal);
}

/**
 * Subscribes a React component to a selected slice of hub state.
 * Only triggers a re-render when `equal(prev, next)` returns `false`.
 */
export function useHubSelector<T>(
  selector: (state: HubState) => T,
  equal: Equality<T> = Object.is,
): T {
  const committed = useRef<CommittedValue<T>>({
    hasValue: false,
    value: undefined as T,
  });

  const getSnapshot = useMemo(
    () =>
      createSelectorStore(
        getHubState,
        subscribeHub,
        selector,
        equal,
        () => committed.current,
      ).getSnapshot,
    [selector, equal],
  );

  // `subscribeHub` stays a stable function reference across renders; React 19 calls
  // `getSnapshot()` inside its store listener and skips scheduling a render whenever
  // `Object.is(prevValue, nextValue)` holds.
  const value = useSyncExternalStore(subscribeHub, getSnapshot, getSnapshot);

  useEffect(() => {
    committed.current.hasValue = true;
    committed.current.value = value;
  }, [value]);

  return value;
}

const selectLoaded = (state: HubState) => state.loaded;
const selectMachines = (state: HubState) => state.machines;

export function useHubLoaded(): boolean {
  return useHubSelector(selectLoaded);
}

export function useMachines(): Machine[] {
  return useHubSelector(selectMachines);
}

/** Subscribes to a single paired computer by id; other machines changing do not re-render. */
export function useMachine(id: string | undefined): Machine | undefined {
  const selector = useCallback(
    (state: HubState) => (id ? state.machines.find((m) => m.id === id) : undefined),
    [id],
  );
  return useHubSelector(selector);
}

/** Subscribes to a single conversation card; unrelated cards or machines do not re-render. */
export function useCard(machineId: string | undefined, terminalId: string | undefined): Card | undefined {
  const selector = useCallback(
    (state: HubState) => {
      if (!machineId || !terminalId) return undefined;
      return state.machines.find((m) => m.id === machineId)?.cards.find((c) => c.id === terminalId);
    },
    [machineId, terminalId],
  );
  return useHubSelector(selector);
}
