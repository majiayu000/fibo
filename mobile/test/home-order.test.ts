// The home screen's groups in the order they render: what wants you first, 在跑 (which wants
// nothing) after 等你验收. Flipped twice (4459fca, 7c94c6c) before 2026-11-08; see
// docs/decisions/2026-11-08-review-above-running.md before moving it again.
import { expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import type { Card, Machine } from '../src/remote/types';
import { arrange, shelve } from '../src/ui/inbox';
import { buildHomeRows } from '../src/ui/homeRows';

const card = (id: string, over: Partial<Card>): Card => ({
  id,
  space: 'sp',
  tab: id,
  cwd: '/repo',
  phase: 'idle',
  agent: 'claude',
  updated: 100,
  ...over,
});

test('asks, then errors, then 等你验收, then 在跑, then the rest', () => {
  const indexSrc = readFileSync(new URL('../src/app/index.tsx', import.meta.url), 'utf8');
  expect(indexSrc).toContain('buildHomeRows(');

  const m: Machine = {
    id: 'm1',
    name: 'Mac',
    status: 'online',
    ops: [],
    spaces: { sp: 'repo' },
    link: {
      machine: 'm1',
      name: 'Mac',
      device: 'd1',
      relay: 'https://relay.example.com',
      code: new Uint8Array(32),
      key: new Uint8Array(32),
    },
    cards: [
      card('ask', { phase: 'waiting', status: 'waiting', status_label: '等你回答', needs_you: true }),
      card('err', { phase: 'idle', status: 'error', status_label: '出错了', needs_you: true }),
      card('rev', { phase: 'idle', status: 'review', status_label: '等你验收', needs_you: true }),
      card('run', { phase: 'working', status: 'running', status_label: '在跑' }),
      card('rest', { phase: 'idle', status: 'fresh', status_label: '新开的' }),
    ],
  };

  const shelf = shelve(arrange([m], []), null);
  const { rows } = buildHomeRows({
    loaded: true,
    machines: [m],
    shelf,
    unsent: [],
    reviewOpen: true,
    runningOpen: true,
    allRunning: false,
    laterOpen: false,
    doneOpen: false,
  });

  const markers = rows.map((r) => (r.kind === 'group' ? `group:${r.group}` : r.kind));
  const order = ['pinned', 'ahead', 'group:review', 'group:running', 'group:behind', 'behind'].map((marker) => {
    const idx = markers.indexOf(marker);
    expect(idx).toBeGreaterThan(-1);
    return idx;
  });
  expect(order).toEqual([...order].sort((a, b) => a - b));
});
