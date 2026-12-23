// Pure unit tests for the home screen FlatList data builder (`src/ui/homeRows.ts`):
// guards exact section order, fold/unfold expansion, sticky header indices, and zero dropped rows.
import { describe, expect, test } from 'bun:test';
import type { Card, Machine } from '../src/remote/types';
import type { Unsent } from '../src/store/outbox';
import { arrange, shelve } from '../src/ui/inbox';
import { sameHomeHub } from '../src/ui/homeHub';
import { buildHomeRows, homeRowKey } from '../src/ui/homeRows';

function makeCard(id: string, over: Partial<Card> = {}): Card {
  return {
    id,
    space: 'sp-1',
    tab: `tab-${id}`,
    cwd: '/repo/a',
    phase: 'idle',
    agent: 'claude',
    title: `Task ${id}`,
    updated: 1_765_000_000,
    ...over,
  };
}

function makeMachine(id: string, cards: Card[], over: Partial<Machine> = {}): Machine {
  return {
    id,
    name: `Mac ${id}`,
    status: 'online',
    ops: ['outcome', 'approvalscope'],
    cards,
    spaces: { 'sp-1': 'fibo', 'sp-2': 'docs' },
    link: {
      machine: id,
      name: `Mac ${id}`,
      device: 'phone-1',
      relay: 'https://relay.example.com',
      code: new Uint8Array(32),
      key: new Uint8Array(32),
    },
    ...over,
  };
}

describe('buildHomeRows', () => {
  test('a computer that answers with something broken says so above its conversations; an offline one does not', () => {
    const broken = makeMachine('m1', [makeCard('run-1', { phase: 'working', status: 'running' })], { warnings: ['工作区保存失败：disk full'] });
    const away = makeMachine('m2', [], { status: 'refused', warnings: ['旧话'] });
    const kinds = (machines: Machine[]) => buildHomeRows({
      loaded: true, machines, shelf: shelve(arrange(machines, []), null), unsent: [], reviewOpen: false,
      runningOpen: true, allRunning: false, laterOpen: false, doneOpen: false,
    }).rows.map(homeRowKey);
    expect(kinds([broken, away])).toEqual(['offline:m2', 'warning:m1', 'g-running', 'm1/run-1', 'quiet']);
    // The screen redraws for it, and when it is over.
    const over = { ...broken, warnings: [] };
    expect(kinds([over])).toEqual(['g-running', 'm1/run-1', 'quiet']);
    expect(sameHomeHub({ loaded: true, machines: [broken] }, { loaded: true, machines: [over] })).toBe(false);
    expect(sameHomeHub({ loaded: true, machines: [broken] }, { loaded: true, machines: [{ ...broken }] })).toBe(true);
  });

  test('renders empty onboarding row when loaded with no paired computers', () => {
    const arranged = arrange([], []);
    const shelf = shelve(arranged, null);
    const { rows, stickyIndices } = buildHomeRows({
      loaded: true,
      machines: [],
      shelf,
      unsent: [],
      reviewOpen: false,
      runningOpen: true,
      allRunning: false,
      laterOpen: false,
      doneOpen: false,
    });
    expect(rows.map((r) => r.kind)).toEqual(['empty', 'quiet']);
    expect(stickyIndices).toEqual([]);
  });

  test('renders nothing row when online machines have an empty shelf', () => {
    const m = makeMachine('m1', []);
    const shelf = shelve(arrange([m], []), null);
    const { rows, stickyIndices } = buildHomeRows({
      loaded: true,
      machines: [m],
      shelf,
      unsent: [],
      reviewOpen: false,
      runningOpen: true,
      allRunning: false,
      laterOpen: false,
      doneOpen: false,
    });
    expect(rows.map((r) => r.kind)).toEqual(['nothing', 'quiet']);
    expect(rows[0]).toEqual({ kind: 'nothing', key: 'nothing', filtered: false });
    expect(stickyIndices).toEqual([]);
  });

  test('preserves full section order, unique keys, and exact sticky header indices across all sections', () => {
    const online = makeMachine('m1', [
      makeCard('ask-1', { phase: 'waiting', status: 'waiting', status_label: '等你回答', needs_you: true, updated: 100 }),
      makeCard('err-1', { phase: 'idle', status: 'error', status_label: '出错了', needs_you: true, updated: 101 }),
      makeCard('rev-1', { phase: 'idle', status: 'review', status_label: '等你验收', needs_you: true, updated: 102 }),
      makeCard('run-1', { phase: 'working', status: 'running', status_label: '在跑', updated: 103 }),
      makeCard('run-2', { phase: 'working', status: 'running', status_label: '在跑', updated: 104 }),
      makeCard('run-3', { phase: 'working', status: 'running', status_label: '在跑', updated: 105 }),
      makeCard('run-4', { phase: 'working', status: 'running', status_label: '在跑', updated: 106 }),
      makeCard('run-5', { phase: 'working', status: 'running', status_label: '在跑', updated: 107 }),
      makeCard('rest-1', { phase: 'idle', status: 'fresh', status_label: '新开的', updated: 108 }),
      makeCard('later-1', { phase: 'idle', outcome: 'deferred', updated: 109 }),
      makeCard('done-1', { phase: 'idle', outcome: 'done', updated: 110 }),
      // Card in another space so selecting 'fibo' triggers the 'elsewhere' banner.
      makeCard('other-ask', { space: 'sp-2', phase: 'waiting', status: 'waiting', status_label: '等你回答', needs_you: true, updated: 111 }),
    ]);
    const refused = makeMachine(
      'm2',
      [makeCard('cached-1', { phase: 'idle', status: 'fresh', status_label: '新开的', updated: 99 })],
      { status: 'refused', error: 'revoked' },
    );
    const machines = [online, refused];
    const arranged = arrange(machines, []);
    const shelf = shelve(arranged, 'fibo');
    const unsent: Unsent[] = [
      { id: 'u1', machine: 'm1', terminal: 'ask-1', session: 's1', text: 'first', at: 1 },
      { id: 'u2', machine: 'm1', terminal: 'ask-1', session: 's1', text: 'second', at: 2, error: 'offline' },
    ];

    const collapsed = buildHomeRows({
      loaded: true,
      machines,
      shelf,
      unsent,
      reviewOpen: false,
      runningOpen: true,
      allRunning: false,
      laterOpen: false,
      doneOpen: false,
    });

    expect(collapsed.rows.map((r) => `${r.kind}:${r.key}`)).toEqual([
      'pinned:m1/ask-1',
      'offline:offline:m2',
      'elsewhere:elsewhere',
      'ahead:m1/err-1',
      'group:g-review',
      'group:g-running',
      'running:m1/run-5',
      'running:m1/run-4',
      'running:m1/run-3',
      'running:m1/run-2',
      'more-running:more-running',
      'group:g-rest',
      'behind:m1/rest-1',
      'group:g-cached',
      'cached:m2/cached-1',
      'group:g-unsent',
      'unsent:unsent:u1',
      'unsent:unsent:u2',
      'group:g-later',
      'group:g-done',
      'quiet:quiet',
    ]);

    // Every sticky index points strictly to a group header row, and no group header is missed.
    const actualGroupIndices = collapsed.rows
      .map((r, i) => (r.kind === 'group' ? i : -1))
      .filter((i) => i >= 0);
    expect(collapsed.stickyIndices).toEqual(actualGroupIndices);

    // Keys must all be unique for FlatList keyExtractor.
    const keys = collapsed.rows.map(homeRowKey);
    expect(new Set(keys).size).toBe(keys.length);

    // Unsent last-row styling marker is accurate.
    const unsentRows = collapsed.rows.filter((r) => r.kind === 'unsent');
    expect(unsentRows.map((r) => r.last)).toEqual([false, true]);

    // Expanding review, allRunning, later, and done reveals every single item with no dropped rows.
    const expanded = buildHomeRows({
      loaded: true,
      machines,
      shelf,
      unsent,
      reviewOpen: true,
      runningOpen: true,
      allRunning: true,
      laterOpen: true,
      doneOpen: true,
    });
    expect(expanded.rows.some((r) => r.kind === 'review' && r.key === 'm1/rev-1')).toBe(true);
    expect(expanded.rows.filter((r) => r.kind === 'running')).toHaveLength(5);
    expect(expanded.rows.some((r) => r.kind === 'more-running')).toBe(false);
    expect(expanded.rows.some((r) => r.kind === 'later' && r.key === 'm1/later-1')).toBe(true);
    expect(expanded.rows.some((r) => r.kind === 'done' && r.key === 'm1/done-1')).toBe(true);
    const expandedGroupIndices = expanded.rows
      .map((r, i) => (r.kind === 'group' ? i : -1))
      .filter((i) => i >= 0);
    expect(expanded.stickyIndices).toEqual(expandedGroupIndices);
  });

  test('collapsing running hides running rows and the more-running button', () => {
    const m = makeMachine('m1', [
      makeCard('run-1', { phase: 'working', status: 'running', status_label: '在跑', updated: 1 }),
      makeCard('run-2', { phase: 'working', status: 'running', status_label: '在跑', updated: 2 }),
      makeCard('run-3', { phase: 'working', status: 'running', status_label: '在跑', updated: 3 }),
      makeCard('run-4', { phase: 'working', status: 'running', status_label: '在跑', updated: 4 }),
      makeCard('run-5', { phase: 'working', status: 'running', status_label: '在跑', updated: 5 }),
    ]);
    const shelf = shelve(arrange([m], []), null);
    const { rows } = buildHomeRows({
      loaded: true,
      machines: [m],
      shelf,
      unsent: [],
      reviewOpen: false,
      runningOpen: false,
      allRunning: false,
      laterOpen: false,
      doneOpen: false,
    });
    expect(rows.map((r) => r.kind)).toEqual(['group', 'quiet']);
  });
});
