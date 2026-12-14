// Fine-grained hub selector tests: verify snapshot reference stability (React 19
// useSyncExternalStore requirement), silent filtering on unrelated machine/card updates,
// and exact notifications when target slices change.
import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';
import type {
  createHubSelector,
  createSelectorStore,
  shallowEqual,
  useCard,
  useHubLoaded,
  useHubSelector,
  useMachine,
  useMachines,
} from '../src/remote/selectors';

// Compile-time guard on the exported selector API surface.
export type _SelectorsApiCheck = [
  typeof shallowEqual,
  typeof createSelectorStore,
  typeof createHubSelector,
  typeof useHubSelector,
  typeof useMachine,
  typeof useCard,
  typeof useHubLoaded,
  typeof useMachines,
];

function runIsolated(script: string): unknown {
  const out = execFileSync(process.execPath, ['-e', script], {
    cwd: new URL('..', import.meta.url).pathname,
    encoding: 'utf8',
    timeout: 15_000,
  });
  return JSON.parse(out.trim());
}

test('createSelectorStore keeps snapshot identity stable and suppresses unrelated notifications', () => {
  const result = runIsolated(`
    import { mock } from 'bun:test';
    import { rn } from './test/rn';
    mock.module('react-native', () => rn());
    mock.module('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {}, deleteItemAsync: async () => {} }));
    mock.module('./src/store/machines', () => ({ loadMachines: async () => [], saveMachine: async () => {}, saveMachineRelays: async () => true, forgetMachine: async () => {}, machineId: (l) => l.machine }));
    mock.module('./src/store/quota', () => ({ forgetQuota: async () => undefined }));

    const { createSelectorStore, shallowEqual } = await import('./src/remote/selectors');

    type Store = {
      a: { status: string; cards: { id: string; phase: string; doing?: string }[] };
      b: { status: string; cards: { id: string; phase: string }[] };
    };
    const cardA1 = { id: 'c1', phase: 'working', doing: 'tests' };
    const cardA2 = { id: 'c2', phase: 'idle' };
    const cardB1 = { id: 'b1', phase: 'idle' };
    let current: Store = {
      a: { status: 'online', cards: [cardA1, cardA2] },
      b: { status: 'online', cards: [cardB1] },
    };
    const listeners = new Set<() => void>();
    const emit = (next: Store) => {
      current = next;
      listeners.forEach((l) => l());
    };
    const listen = (l: () => void) => {
      listeners.add(l);
      return () => { listeners.delete(l); };
    };

    const sliceA = createSelectorStore(() => current, listen, (s) => s.a);
    const sliceCardA1 = createSelectorStore(() => current, listen, (s) => s.a.cards.find((c) => c.id === 'c1'));
    const derivedA = createSelectorStore(
      () => current,
      listen,
      (s) => ({ status: s.a.status, phase: s.a.cards.find((c) => c.id === 'c1')?.phase ?? null }),
      shallowEqual,
    );

    let aHits = 0;
    let c1Hits = 0;
    let derivedHits = 0;
    const unsubA = sliceA.subscribe(() => { aHits++; });
    const unsubC1 = sliceCardA1.subscribe(() => { c1Hits++; });
    const unsubDerived = derivedA.subscribe(() => { derivedHits++; });

    // React 19 snapshot stability: repeated reads without changes return identical references.
    const d0 = derivedA.getSnapshot();
    const d0Repeat = derivedA.getSnapshot();
    const stableRepeat = Object.is(d0, d0Repeat);

    const a0 = sliceA.getSnapshot();
    const c10 = sliceCardA1.getSnapshot();

    // 1) Unrelated machine B changes -> machine A, card A1, and derived A stay silent & identical.
    emit({ ...current, b: { status: 'offline', cards: [cardB1] } });
    const afterB = {
      aSame: Object.is(a0, sliceA.getSnapshot()),
      c1Same: Object.is(c10, sliceCardA1.getSnapshot()),
      derivedSame: Object.is(d0, derivedA.getSnapshot()),
      hits: [aHits, c1Hits, derivedHits],
    };

    // 2) Unrelated card A2 on machine A changes -> machine A notifies, card A1 & derived A stay silent.
    emit({ ...current, a: { ...current.a, cards: [cardA1, { id: 'c2', phase: 'working' }] } });
    const afterA2 = {
      aChanged: !Object.is(a0, sliceA.getSnapshot()),
      c1Same: Object.is(c10, sliceCardA1.getSnapshot()),
      derivedSame: Object.is(d0, derivedA.getSnapshot()),
      hits: [aHits, c1Hits, derivedHits],
    };

    // 3) Card A1 changes only 'doing' (same phase) -> machine A & card A1 notify, derived A stays silent!
    emit({ ...current, a: { ...current.a, cards: [{ ...cardA1, doing: 'lint' }, current.a.cards[1]] } });
    const afterDoing = {
      c1Changed: !Object.is(c10, sliceCardA1.getSnapshot()),
      derivedSame: Object.is(d0, derivedA.getSnapshot()),
      hits: [aHits, c1Hits, derivedHits],
    };

    // 4) Card A1 changes phase -> derived A finally notifies with a new reference.
    emit({ ...current, a: { ...current.a, cards: [{ ...cardA1, phase: 'waiting' }, current.a.cards[1]] } });
    const afterPhase = {
      derivedChanged: !Object.is(d0, derivedA.getSnapshot()),
      derivedPhase: derivedA.getSnapshot().phase,
      hits: [aHits, c1Hits, derivedHits],
    };

    unsubA();
    unsubC1();
    unsubDerived();

    console.log(JSON.stringify({
      stableRepeat,
      shallowChecks: {
        eqObj: shallowEqual({ a: 1, b: 'x' }, { a: 1, b: 'x' }),
        neqObj: shallowEqual({ a: 1 }, { a: 2 }),
        neqKeys: shallowEqual({ a: 1 }, { a: 1, b: undefined } as unknown as { a: number }),
        eqArr: shallowEqual([1, 2], [1, 2]),
        neqArr: shallowEqual([1, 2], [1, 3]),
        eqNaN: shallowEqual(NaN, NaN),
      },
      afterB,
      afterA2,
      afterDoing,
      afterPhase,
    }));
  `);

  expect(result).toEqual({
    stableRepeat: true,
    shallowChecks: {
      eqObj: true,
      neqObj: false,
      neqKeys: false,
      eqArr: true,
      neqArr: false,
      eqNaN: true,
    },
    afterB: { aSame: true, c1Same: true, derivedSame: true, hits: [0, 0, 0] },
    afterA2: { aChanged: true, c1Same: true, derivedSame: true, hits: [1, 0, 0] },
    afterDoing: { c1Changed: true, derivedSame: true, hits: [2, 1, 0] },
    afterPhase: { derivedChanged: true, derivedPhase: 'waiting', hits: [3, 2, 1] },
  });
});

test('hub selectors and React hooks re-render only when their target machine or card changes', () => {
  const result = runIsolated(`
    import { mock } from 'bun:test';
    import { rn } from './test/rn';
    mock.module('react-native', () => rn());
    mock.module('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {}, deleteItemAsync: async () => {} }));
    mock.module('./src/store/machines', () => ({ loadMachines: async () => [], saveMachine: async () => {}, saveMachineRelays: async () => true, forgetMachine: async () => {}, machineId: (l) => l.machine }));
    mock.module('./src/store/quota', () => ({ forgetQuota: async () => undefined }));

    // Minimal React 19 hook driver mirroring subscribeToStore + checkIfSnapshotChanged + Object.is.
    type HookSlot = {
      refs: { current: unknown }[];
      memos: { deps: unknown[]; value: unknown }[];
      effects: (() => void)[];
      sub?: { unsub: () => void; getSnapshot: () => unknown; value: unknown; onRerender: () => void };
    };
    let activeSlot: HookSlot | null = null;
    let refIdx = 0;
    let memoIdx = 0;
    const sameDeps = (a: unknown[], b: unknown[]) => a.length === b.length && a.every((v, i) => Object.is(v, b[i]));
    const React = await import('react');
    mock.module('react', () => ({
      ...React,
      useRef: (initial: unknown) => {
        const idx = refIdx++;
        if (!activeSlot!.refs[idx]) activeSlot!.refs[idx] = { current: initial };
        return activeSlot!.refs[idx];
      },
      useMemo: (factory: () => unknown, deps: unknown[]) => {
        const idx = memoIdx++;
        const prev = activeSlot!.memos[idx];
        if (prev && sameDeps(prev.deps, deps)) return prev.value;
        const value = factory();
        activeSlot!.memos[idx] = { deps, value };
        return value;
      },
      useCallback: (fn: unknown, deps: unknown[]) => {
        const idx = memoIdx++;
        const prev = activeSlot!.memos[idx];
        if (prev && sameDeps(prev.deps, deps)) return prev.value;
        activeSlot!.memos[idx] = { deps, value: fn };
        return fn;
      },
      useEffect: (fn: () => void) => {
        activeSlot!.effects.push(fn);
      },
      useSyncExternalStore: (subscribe: (cb: () => void) => () => void, getSnapshot: () => unknown) => {
        const value = getSnapshot();
        const second = getSnapshot();
        if (!Object.is(value, second)) {
          throw new Error('getSnapshot returned an unstable reference on repeated reads');
        }
        const slot = activeSlot!;
        if (!slot.sub) {
          const entry = {
            getSnapshot,
            value,
            onRerender: () => {},
            unsub: () => {},
          };
          entry.unsub = subscribe(() => {
            const next = entry.getSnapshot();
            if (!Object.is(entry.value, next)) {
              entry.onRerender();
            }
          });
          slot.sub = entry;
        } else {
          slot.sub.getSnapshot = getSnapshot;
          slot.sub.value = value;
        }
        return value;
      },
    }));

    const hub = await import('./src/remote/hub');
    const { createHubSelector, shallowEqual, useCard, useHubSelector, useMachine } = await import('./src/remote/selectors');

    type FakeCard = { id: string; space: string; tab: string; cwd: string; phase: 'working' | 'waiting' | 'idle' | 'shell'; doing?: string };
    const cardsByMachine: Record<string, { rev: number; order: string[]; changed: FakeCard[] }> = {
      m1: {
        rev: 1,
        order: ['t1', 't2'],
        changed: [
          { id: 't1', space: 's1', tab: 'tab1', cwd: '/a', phase: 'working', doing: 'build' },
          { id: 't2', space: 's1', tab: 'tab2', cwd: '/b', phase: 'idle' },
        ],
      },
      m2: {
        rev: 1,
        order: ['t9'],
        changed: [
          { id: 't9', space: 's2', tab: 'tab9', cwd: '/c', phase: 'idle' },
        ],
      },
    };

    class FakeRemote {
      readonly relay = 'ws://test';
      ended: unknown = null;
      private handlers: ((e: unknown) => void)[] = [];
      constructor(private id: string) {}
      async request(op: string) {
        if (op === 'hello') return { version: 2, role: 'full', ops: ['cards', 'send'], machine: { name: this.id }, os: 'macos' };
        if (op === 'cards') return cardsByMachine[this.id];
        return {};
      }
      async stream() { return { stream: 1, close: async () => undefined }; }
      onEnded(h: (e: unknown) => void) { this.handlers.push(h); }
      close() {
        if (this.ended) return;
        this.ended = { code: 1000, reason: '' };
        for (const h of this.handlers) h(this.ended);
      }
    }

    const link = (id: string) => ({
      machine: id, name: id, device: 'phone', relay: 'ws://test',
      code: new Uint8Array(32), key: new Uint8Array(32),
    });

    hub.stage([link('m1'), link('m2')], async (l) => new FakeRemote(l.machine) as never);
    await hub.start();
    await new Promise((r) => setTimeout(r, 20));

    function mountHook<T>(renderFn: () => T) {
      const slot: HookSlot = { refs: [], memos: [], effects: [] };
      let renders = 0;
      let latest: T = undefined as T;
      const run = () => {
        renders++;
        refIdx = 0;
        memoIdx = 0;
        slot.effects = [];
        activeSlot = slot;
        latest = renderFn();
        activeSlot = null;
        for (const eff of slot.effects) eff();
        if (slot.sub) slot.sub.onRerender = run;
      };
      run();
      return {
        get renders() { return renders; },
        get value() { return latest; },
        unmount: () => slot.sub?.unsub(),
      };
    }

    const m1Hook = mountHook(() => useMachine('m1'));
    const t1Hook = mountHook(() => useCard('m1', 't1'));
    const phaseHook = mountHook(() =>
      useHubSelector((s) => ({
        phase: s.machines.find((m) => m.id === 'm1')?.cards.find((c) => c.id === 't1')?.phase ?? null,
      }), shallowEqual),
    );
    const hubStoreM1 = createHubSelector((s) => s.machines.find((m) => m.id === 'm1'));
    let hubStoreM1Hits = 0;
    const unsubStoreM1 = hubStoreM1.subscribe(() => { hubStoreM1Hits++; });
    const m1Before = hubStoreM1.getSnapshot();
    const t1Before = t1Hook.value;
    const phaseBefore = phaseHook.value;

    // 1) Update ONLY m2: m1 hook, t1 card hook, phase selector, and m1 hub selector must NOT trigger!
    cardsByMachine.m2 = {
      rev: 2,
      order: ['t9'],
      changed: [{ id: 't9', space: 's2', tab: 'tab9', cwd: '/c', phase: 'working' }],
    };
    await hub.refresh('m2');
    const afterM2 = {
      m1Renders: m1Hook.renders,
      t1Renders: t1Hook.renders,
      phaseRenders: phaseHook.renders,
      hubStoreM1Hits,
      m1SameRef: Object.is(m1Before, hubStoreM1.getSnapshot()),
      t1SameRef: Object.is(t1Before, t1Hook.value),
      phaseSameRef: Object.is(phaseBefore, phaseHook.value),
    };

    // 2) Update ONLY m1/t2 (unrelated card on same machine): m1 re-renders, t1 & phase do NOT!
    cardsByMachine.m1 = {
      rev: 2,
      order: ['t1', 't2'],
      changed: [{ id: 't2', space: 's1', tab: 'tab2', cwd: '/b', phase: 'working' }],
    };
    await hub.refresh('m1');
    const afterT2 = {
      m1Renders: m1Hook.renders,
      t1Renders: t1Hook.renders,
      phaseRenders: phaseHook.renders,
      hubStoreM1Hits,
      t1SameRef: Object.is(t1Before, t1Hook.value),
      phaseSameRef: Object.is(phaseBefore, phaseHook.value),
    };

    // 3) Update m1/t1 'doing' while keeping phase === 'working': t1 re-renders, phaseHook stays silent!
    cardsByMachine.m1 = {
      rev: 3,
      order: ['t1', 't2'],
      changed: [{ id: 't1', space: 's1', tab: 'tab1', cwd: '/a', phase: 'working', doing: 'test' }],
    };
    await hub.refresh('m1');
    const afterT1Doing = {
      m1Renders: m1Hook.renders,
      t1Renders: t1Hook.renders,
      phaseRenders: phaseHook.renders,
      t1Doing: t1Hook.value?.doing,
      phaseSameRef: Object.is(phaseBefore, phaseHook.value),
    };

    // 4) Update m1/t1 phase to 'waiting': phaseHook now re-renders with 'waiting'!
    cardsByMachine.m1 = {
      rev: 4,
      order: ['t1', 't2'],
      changed: [{ id: 't1', space: 's1', tab: 'tab1', cwd: '/a', phase: 'waiting', doing: 'test' }],
    };
    await hub.refresh('m1');
    const afterT1Phase = {
      m1Renders: m1Hook.renders,
      t1Renders: t1Hook.renders,
      phaseRenders: phaseHook.renders,
      phaseValue: phaseHook.value.phase,
    };

    unsubStoreM1();
    m1Hook.unmount();
    t1Hook.unmount();
    phaseHook.unmount();
    await hub.forget('m1');
    await hub.forget('m2');

    console.log(JSON.stringify({ afterM2, afterT2, afterT1Doing, afterT1Phase }));
  `);

  expect(result).toEqual({
    afterM2: {
      m1Renders: 1,
      t1Renders: 1,
      phaseRenders: 1,
      hubStoreM1Hits: 0,
      m1SameRef: true,
      t1SameRef: true,
      phaseSameRef: true,
    },
    afterT2: {
      m1Renders: 2,
      t1Renders: 1,
      phaseRenders: 1,
      hubStoreM1Hits: 1,
      t1SameRef: true,
      phaseSameRef: true,
    },
    afterT1Doing: {
      m1Renders: 3,
      t1Renders: 2,
      phaseRenders: 1,
      t1Doing: 'test',
      phaseSameRef: true,
    },
    afterT1Phase: {
      m1Renders: 4,
      t1Renders: 3,
      phaseRenders: 2,
      phaseValue: 'waiting',
    },
  });
});
