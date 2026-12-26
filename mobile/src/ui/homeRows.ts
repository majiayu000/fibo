// Pure data model for the home screen's virtualized FlatList: keeps section order, fold
// visibility, and sticky header indices deterministic and testable without React Native.
import type { Machine } from '../remote/types';
import type { Unsent } from '../store/outbox';
import {
  type Item,
  type Shelf,
  elsewhereLine,
  itemKey,
  offlineRows,
  runningShown,
} from './inbox';
import { warned } from './warned';

export type HomeGroupKind = 'review' | 'running' | 'behind' | 'cached' | 'unsent' | 'later' | 'done' | 'ended' | 'external';

export type HomeRow =
  | { kind: 'empty'; key: 'empty' }
  | { kind: 'pinned'; key: string; item: Item; index: number }
  | { kind: 'offline'; key: string; machine: Machine }
  | { kind: 'warning'; key: string; machine: Machine }
  | { kind: 'elsewhere'; key: 'elsewhere'; asks: string; runs: string }
  | { kind: 'ahead'; key: string; item: Item }
  | {
      kind: 'group';
      key: string;
      group: HomeGroupKind;
      count: number;
      open?: boolean;
      items?: Item[];
      sticky: true;
    }
  | { kind: 'review'; key: string; item: Item }
  | { kind: 'running'; key: string; item: Item }
  | { kind: 'more-running'; key: 'more-running'; count: number }
  | { kind: 'behind'; key: string; item: Item }
  | { kind: 'cached'; key: string; item: Item }
  | { kind: 'nothing'; key: 'nothing'; filtered: boolean }
  | { kind: 'unsent'; key: string; unsent: Unsent; last: boolean }
  | { kind: 'later'; key: string; item: Item }
  | { kind: 'done'; key: string; item: Item }
  | { kind: 'ended'; key: string; item: Item }
  | { kind: 'more-ended'; key: 'more-ended'; count: number }
  | { kind: 'quiet'; key: 'quiet' };

export type HomeRowInput = {
  loaded: boolean;
  machines: Machine[];
  shelf: Shelf;
  unsent: Unsent[];
  reviewOpen: boolean;
  runningOpen: boolean;
  allRunning: boolean;
  laterOpen: boolean;
  doneOpen: boolean;
  endedOpen?: boolean;
  externalOpen?: boolean;
};

export type HomeList = {
  rows: HomeRow[];
  stickyIndices: number[];
};

export const homeRowKey = (row: HomeRow): string => row.key;

/**
 * Flattens all home screen sections into a single ordered array for FlatList along with the
 * exact indices of its sticky section headers.
 * Order (docs/decisions/2026-11-08-review-above-running.md):
 * empty -> pinned -> offline -> warning -> elsewhere -> ahead -> review -> running -> behind -> cached
 * -> nothing -> unsent -> later -> done -> ended -> external -> quiet.
 */
export function buildHomeRows(input: HomeRowInput): HomeList {
  const { loaded, machines, shelf, unsent, reviewOpen, runningOpen, allRunning, laterOpen, doneOpen, endedOpen = false, externalOpen = false } = input;
  const rows: HomeRow[] = [];
  const stickyIndices: number[] = [];

  const pushSticky = (row: Extract<HomeRow, { kind: 'group' }>) => {
    stickyIndices.push(rows.length);
    rows.push(row);
  };

  if (loaded && machines.length === 0) {
    rows.push({ kind: 'empty', key: 'empty' });
  }

  // What asks you first: a computer coming and going, or a group opening, pushes nothing you could tap.
  shelf.pinned.forEach((item, index) => {
    rows.push({ kind: 'pinned', key: itemKey(item), item, index });
  });

  offlineRows(machines).forEach((machine) => {
    rows.push({ kind: 'offline', key: `offline:${machine.id}`, machine });
  });

  // Reachable, but part of its background program is down: what it lists may be old.
  machines.filter((m) => warned(m).length > 0).forEach((machine) => {
    rows.push({ kind: 'warning', key: `warning:${machine.id}`, machine });
  });

  const away = elsewhereLine(shelf);
  if (away) {
    rows.push({ kind: 'elsewhere', key: 'elsewhere', asks: away.asks, runs: away.runs });
  }

  shelf.ahead.forEach((item) => {
    rows.push({ kind: 'ahead', key: itemKey(item), item });
  });

  // Review above running: review wants your eyes, running wants nothing
  // (docs/decisions/2026-11-08-review-above-running.md).
  if (shelf.review.length > 0) {
    pushSticky({
      kind: 'group',
      key: 'g-review',
      group: 'review',
      count: shelf.review.length,
      open: reviewOpen,
      items: shelf.review,
      sticky: true,
    });
    if (reviewOpen) {
      shelf.review.forEach((item) => {
        rows.push({ kind: 'review', key: itemKey(item), item });
      });
    }
  }

  if (shelf.running.length > 0) {
    pushSticky({
      kind: 'group',
      key: 'g-running',
      group: 'running',
      count: shelf.running.length,
      open: runningOpen,
      items: shelf.running,
      sticky: true,
    });
    if (runningOpen) {
      const visible = runningShown(shelf.running, allRunning);
      visible.forEach((item) => {
        rows.push({ kind: 'running', key: itemKey(item), item });
      });
      if (!allRunning && shelf.running.length > visible.length) {
        rows.push({ kind: 'more-running', key: 'more-running', count: shelf.running.length });
      }
    }
  }

  if (shelf.behind.length > 0) {
    pushSticky({
      kind: 'group',
      key: 'g-rest',
      group: 'behind',
      count: shelf.behind.length,
      items: shelf.behind,
      sticky: true,
    });
    shelf.behind.forEach((item) => {
      rows.push({ kind: 'behind', key: itemKey(item), item });
    });
  }

  if (shelf.cached.length > 0) {
    pushSticky({
      kind: 'group',
      key: 'g-cached',
      group: 'cached',
      count: shelf.cached.length,
      sticky: true,
    });
    shelf.cached.forEach((item) => {
      rows.push({ kind: 'cached', key: itemKey(item), item });
    });
  }

  if (loaded && machines.some((m) => m.status === 'online') && shelf.empty) {
    rows.push({ kind: 'nothing', key: 'nothing', filtered: shelf.filter !== null });
  }

  if (unsent.length > 0) {
    pushSticky({
      kind: 'group',
      key: 'g-unsent',
      group: 'unsent',
      count: unsent.length,
      sticky: true,
    });
    unsent.forEach((item, index) => {
      rows.push({
        kind: 'unsent',
        key: `unsent:${item.id}`,
        unsent: item,
        last: index === unsent.length - 1,
      });
    });
  }

  if (shelf.later.length > 0) {
    pushSticky({
      kind: 'group',
      key: 'g-later',
      group: 'later',
      count: shelf.later.length,
      open: laterOpen,
      sticky: true,
    });
    if (laterOpen) {
      shelf.later.forEach((item) => {
        rows.push({ kind: 'later', key: itemKey(item), item });
      });
    }
  }

  if (shelf.done.length > 0) {
    pushSticky({
      kind: 'group',
      key: 'g-done',
      group: 'done',
      count: shelf.done.length,
      open: doneOpen,
      sticky: true,
    });
    if (doneOpen) {
      shelf.done.forEach((item) => {
        rows.push({ kind: 'done', key: itemKey(item), item });
      });
    }
  }

  // No terminal of their own: under everything that has one.
  const more = shelf.filter === null ? machines.reduce((n, m) => n + (m.othersMore ?? 0), 0) : 0;
  for (const [group, open, items] of [['ended', endedOpen, shelf.ended], ['external', externalOpen, shelf.external]] as const) {
    if (items.length) {
      pushSticky({ kind: 'group', key: `g-${group}`, group, count: items.length, open, sticky: true });
      if (!open) continue;
      items.forEach((item) => {
        rows.push({ kind: 'ended', key: itemKey(item), item });
      });
    }
    // A full page of live conversations can leave no ended group to expand.
    if (group === 'ended' && more > 0) rows.push({ kind: 'more-ended', key: 'more-ended', count: more });
  }

  rows.push({ kind: 'quiet', key: 'quiet' });

  return { rows, stickyIndices };
}
