// Where the inbox puts things, and when it may move them. A tap lands on what is under the
// finger by the time it comes down: what asks you must not change places on its own, or
// 「允许」 lands on another card. Pure, so tests run it without React Native.
import { tr } from '../i18n';
import type { Machine } from '../remote/hub';
import { cardTitle } from './format';
import { type Shown, launchShown, launchTrouble, otherCards } from './others';
import { isWindowsFolder, windowsPathKey } from './spaces';
import { rank, spaceName, stateLine, statusKey, statusWord } from './status';

export type Item = { m: Machine; c: Shown };

export const itemKey = ({ m, c }: Item) => `${m.id}/${c.id}`;

/** On a computer that can answer now, and asking: an approval, a question, a folder to trust. */
const asks = ({ m, c }: Item) => m.status === 'online' && rank(c) <= 1;

const newest = (a: Item, b: Item) => (b.c.updated ?? 0) - (a.c.updated ?? 0);

/** Conversations sorted into the inbox, 稍后提醒 and 已标记完成, and the ones apart from them:
 *  ended, and running in another program on the computer. One in the background is as any other. */
export function sort(machines: Machine[]) {
  const inbox: Item[] = [];
  const later: Item[] = [];
  const done: Item[] = [];
  const ended: Item[] = [];
  const external: Item[] = [];
  for (const m of machines) {
    const shown: Shown[] = [...m.cards, ...otherCards(m)];
    for (const c of shown) {
      if (!c.agent && !launchShown(c)) continue;
      const item = { m, c };
      // A live prompt stays reachable after closing. A deferred one waits for the
      // host to bring it back, unless the CLI has an approval or startup prompt.
      const answers = c.other !== 'ended' && (c.needs_you || rank(c) <= 1 || (c.phase === 'waiting' && c.outcome !== 'deferred'));
      // A turn under way outranks what you decided before it, here as on the computer: put in
      // a fold, a conversation still changing files read 已标记完成.
      const shows = answers || (c.other !== 'ended' && statusKey(c) === 'running');
      if (c.outcome === 'abandoned' && !shows) continue;
      if (c.outcome === 'done' && !shows) done.push(item);
      else if (c.outcome === 'deferred' && !shows) later.push(item);
      else if (c.other === 'ended') ended.push(item);
      else if (c.other === 'external') external.push(item);
      else inbox.push(item);
    }
  }
  inbox.sort((a, b) => rank(a.c) - rank(b.c) || newest(a, b));
  later.sort(newest);
  for (const group of [done, ended, external]) group.sort(newest);
  return { inbox, later, done, ended, external };
}

export type Arranged = {
  /** The keys of `pinned`, to hand to the next `arrange`. */
  pins: string[];
  /** What asks you: in the order it appeared, whatever else changes. */
  pinned: Item[];
  /** The rest of the inbox: errors, what runs, the rest; newest first within. */
  rest: Item[];
  later: Item[];
  done: Item[];
  ended: Item[];
  external: Item[];
  offline: Machine[];
};

/**
 * The inbox from the machines' cards, as `sort` lists them. `pins` is the order last time:
 * what still asks keeps its place and what is new goes after it, so nothing pushes a card
 * down. Several new at once go oldest first, the order they would have come in one by one.
 */
export function arrange(machines: Machine[], pins: string[]): Arranged {
  const { inbox, later, done, ended, external } = sort(machines);
  const asking = new Map(inbox.filter(asks).map((i) => [itemKey(i), i]));
  const kept = pins.filter((k) => asking.has(k));
  const had = new Set(kept);
  const fresh = [...asking.values()]
    .filter((i) => !had.has(itemKey(i)))
    .sort((a, b) => (a.c.updated ?? 0) - (b.c.updated ?? 0) || itemKey(a).localeCompare(itemKey(b)))
    .map(itemKey);
  const order = [...kept, ...fresh];
  return {
    pins: order,
    pinned: order.map((k) => asking.get(k)!),
    rest: inbox.filter((i) => !asking.has(itemKey(i))),
    later,
    done,
    ended,
    external,
    offline: machines.filter((m) => m.status !== 'online'),
  };
}

/** A 稍后提醒 whose hour is up: you asked to be reminded, so it does not go quietly into a fold. */
const reminder = ({ c }: Item) => rank(c) === 4 && (c.reminder_due || c.outcome === 'deferred');

// A stopped turn can still need attention without asking for an answer. The host
// decides which interruptions count, and statusKey keeps an approval ahead of one.
const interrupted = ({ c }: Item) => c.needs_you && statusKey(c) === 'paused';

/** What is yours to act on now. A pause stays quiet, like an ordinary review. */
const acts = (i: Item) => i.m.status === 'online' && !i.c.launch && (rank(i.c) <= 2 || reminder(i));

/** One entry of the space filter; `name` null is 全部. `count` is its inbox, `acts` what of that is yours to act on. */
export type Chip = { name: string | null; count: number; acts: number };

/** What a tap on a space's chip shows: that space alone, or every space again when it already was. */
export const tapSpace = (tapped: string | null, filter: string | null): string | null => (tapped === filter ? null : tapped);

/** Where to scroll a row of chips so one shows whole (`pad` clear of the edge), or null when it
 *  already does. A chip's x is in the row's content, padding included. */
export function revealX(chip: { x: number; width: number }, scrolled: number, view: number, pad: number): number | null {
  if (view <= 0) return null;
  if (chip.x - pad < scrolled) return Math.max(0, chip.x - pad);
  if (chip.x + chip.width + pad > scrolled + view) return chip.x + chip.width + pad - view;
  return null;
}

export type Shelf = {
  /** The space shown, null for all. A saved choice whose space has gone reads as all. */
  filter: string | null;
  /** Empty with fewer than two spaces. By name, so a chip never moves under a finger. */
  chips: Chip[];
  pinned: Item[];
  /** Errors, reminders that came back, and interruptions still needing attention. */
  ahead: Item[];
  /** 等你验收: it folds into one line, still in the inbox. */
  review: Item[];
  /** What runs: nothing to do here yet, so it shows `RUNNING_PREVIEW` at first and does not push 等你验收 away. */
  running: Item[];
  /** What rests on a connected computer: below the fold line. */
  behind: Item[];
  /** Last seen inbox cards from computers without a live snapshot. */
  cached: Item[];
  later: Item[];
  done: Item[];
  /** With no terminal left, and in another terminal program: folded, and in no count. */
  ended: Item[];
  external: Item[];
  /** What is yours to act on in the spaces the filter hides. Never hidden without this. */
  elsewhere: number;
  /** What runs in the spaces the filter hides, on a computer that can hear you: said beside
   *  `elsewhere`, or a filter hides every 在跑 without a word (2026-11-12, on a real phone). */
  runningElsewhere: Item[];
  /** Over all spaces: what is yours to act on, and all the host counts as yours, 等你验收 included. */
  acts: number;
  waiting: number;
  /** Nothing of the inbox in the space shown; folded cards count as something. */
  empty: boolean;
};

function spaceChips(counted: Item[], names: Set<string>): Chip[] {
  const chip = (name: string | null, items: Item[]): Chip => ({ name, count: items.length, acts: items.filter(acts).length });
  return [chip(null, counted), ...[...names].sort((x, y) => x.localeCompare(y))
    .map(n => chip(n, counted.filter(i => spaceName(i.m, i.c) === n)))];
}

/**
 * What the screen lays out from `arrange`. It takes the result and leaves `pins` alone: the
 * filter and the fold decide what shows, never in what order what asks you stays.
 */
export function shelve(a: Arranged, selected: string | null): Shelf {
  const inbox = [...a.pinned, ...a.rest];
  const name = (i: Item) => spaceName(i.m, i.c);
  const names = new Set([...inbox, ...a.later, ...a.done].map(name));
  const chips = names.size < 2 ? [] : spaceChips(inbox, names);
  const filter = selected !== null && chips.some((chip) => chip.name === selected) ? selected : null;
  const here = (i: Item) => filter === null || name(i) === filter;
  const rest = a.rest.filter(here);
  const live = rest.filter((i) => i.m.status === 'online');
  const first = live.filter((i) => rank(i.c) <= 2);
  return {
    filter,
    chips,
    pinned: a.pinned.filter(here),
    ahead: [...first, ...live.filter(reminder), ...live.filter(interrupted)],
    review: live.filter((i) => rank(i.c) === 4 && !reminder(i)),
    running: live.filter((i) => rank(i.c) === 3),
    behind: live.filter((i) => rank(i.c) > 4 && !interrupted(i)),
    cached: rest.filter((i) => i.m.status !== 'online'),
    later: a.later.filter(here),
    done: a.done.filter(here),
    ended: a.ended.filter(here),
    external: a.external.filter(here),
    elsewhere: inbox.filter((i) => !here(i) && acts(i)).length,
    runningElsewhere: inbox.filter((i) => !here(i) && i.m.status === 'online' && rank(i.c) === 3),
    acts: inbox.filter(acts).length,
    waiting: inbox.filter((i) => acts(i) || (i.m.status === 'online' && i.c.needs_you)).length,
    empty: !inbox.some(here),
  };
}

// Running and background share one group (core Status::moving). A newer background
// card must not label a mixed group as all in background. Keep each row's own word.
function groupWord(items: Item[]): string {
  const first = items[0];
  if (!first) return '';
  const active = statusKey(first.c) === 'background'
    ? items.find(({ c }) => statusKey(c) === 'running' && c.status_label)
    : undefined;
  return statusWord((active ?? first).c);
}

/** The fold's line, in the word the host gives these cards. */
export const foldLabel = (items: Item[]) => {
  const word = groupWord(items);
  return word ? `${word} · ${items.length}` : `${items.length}`;
};

/**
 * The line over what rests (新开的, a bare terminal): its own, or the rows read as part of
 * 在跑 right above them, even with 在跑 folded (2026-11-17 phone walk: 「在跑 · 4」 over five rows).
 * One word when they share it, else 其他.
 */
export const restLabel = (items: Item[]) => {
  // A host-excluded wait can still be opened, but must not become a second wait count.
  const words = new Set(items.map(({ c }) => c.phase === 'waiting' ? '' : statusWord(c)));
  const [word] = words;
  return words.size === 1 && word ? `${word} · ${items.length}` : tr('其他 · {n}', { n: items.length });
};

/** The banner over a filtered list: what asks you elsewhere, then what runs there, in the host's word. */
export function elsewhereLine(s: Shelf): { asks: string; runs: string } | null {
  if (s.filter === null) return null;
  const n = s.runningElsewhere.length;
  const word = groupWord(s.runningElsewhere);
  const runs = n && word ? tr('{n} 个{word}', { n, word }) : '';
  if (s.elsewhere > 0) return { asks: tr('其他空间还有 {n} 件等你', { n: s.elsewhere }), runs: runs && ` · ${runs}` };
  return runs ? { asks: '', runs: tr('其他空间 {what}', { what: runs }) } : null;
}

/** What asks you in the conversations other than the open one, as the home screen pins them. */
export const asksElsewhere = (machines: Machine[], machine: string, terminal: string, session?: string | null): Item[] =>
  arrange(machines, []).pinned.filter((i) => i.m.id !== machine || (i.c.id !== terminal && (!session || i.c.session !== session)));

/**
 * The line an open conversation shows for them, or they wait unseen until you go back to the
 * home screen. One is named and a tap opens it (`one`); several are counted and a tap goes home.
 */
export function asksElsewhereLine(items: Item[]): { text: string; go: string; one: Item | null } | null {
  const [one] = items;
  if (!one) return null;
  if (items.length > 1) return { text: tr('其他会话还有 {n} 件等你', { n: items.length }), go: tr('回首页'), one: null };
  return { text: tr('另一个会话{word}：{title}', { word: stateLine(one.c), title: cardTitle(one.c) }), go: tr('去看'), one };
}

/** How long after a card appears or changes a tap on its buttons does nothing. */
export const SETTLE_MS = 600;
/** How long the list must be still after scrolling before it may move again. */
export const SCROLL_QUIET_MS = 150;
/** A finger that long down is a lost touch-end: a frozen inbox would hide what needs you. */
export const TOUCH_LIMIT_MS = 10_000;

/** The header and index are known at render time. Native layout also catches a taller card above. */
export const cardPlace = (header: number, nth: number, layout: string) => `${header}/${nth}/${layout}`;

// React Native Web reports size changes, but a following cell can move without resizing.
export type WebCardCells = Map<number, {
  node: Pick<HTMLElement, 'offsetTop' | 'offsetWidth' | 'offsetHeight'>;
  setLayout: (box: string) => void;
}>;

export function measureWebCards(cells: WebCardCells, from: number) {
  for (const [i, { node, setLayout }] of cells) {
    if (i >= from) setLayout(`${node.offsetTop}/${node.offsetWidth}/${node.offsetHeight}`);
  }
}

/** What the content under a card's buttons was, and when it last changed. */
export type Settle = { key: string; at: number };

/** `key` says what the buttons belong to and where they are: any change starts the wait again. */
export const settleNext = (last: Settle | null, key: string, now: number): Settle => (last?.key === key ? last : { key, at: now });

/** Milliseconds until a tap counts; 0 once it does. */
export const settleLeft = (s: Settle, now: number, ms = SETTLE_MS) => Math.max(0, s.at + ms - now);

export type Hold = { touching: boolean; touchedAt: number; scrolledAt: number };

export const HOLD_NONE: Hold = { touching: false, touchedAt: 0, scrolledAt: 0 };

/** Milliseconds the list stays as it is: a finger down or a scroll not yet still. 0 when it may move. */
export function holdLeft(h: Hold, now: number): number {
  const touch = h.touching ? h.touchedAt + TOUCH_LIMIT_MS - now : 0;
  const scroll = h.scrolledAt + SCROLL_QUIET_MS - now;
  return Math.max(0, touch, scroll);
}

/**
 * The line under the Fibo mark: what the space shown holds now, most urgent first, two kinds
 * at most (「1 个等你回答 · 2 个等你验收」). The words are the computer's own status labels.
 * `urgent` when something cannot go on without you.
 */
export function pulse(s: Shelf): { text: string; urgent: boolean } {
  const items = [...s.pinned, ...s.ahead, ...s.running, ...s.review].filter((i) => i.m.status === 'online' && !launchTrouble(i.c));
  const groups = new Map<string, { rank: number; n: number }>();
  for (const { c } of items) {
    const word = statusWord(c);
    if (!word) continue;
    const g = groups.get(word) ?? { rank: rank(c), n: 0 };
    g.rank = Math.min(g.rank, rank(c));
    g.n += 1;
    groups.set(word, g);
  }
  // Running (rank 3) comes after review, including reminders, and interrupted turns.
  const order = (r: number) => (r === 3 ? 6 : r);
  const top = [...groups].sort((a, b) => order(a[1].rank) - order(b[1].rank) || b[1].n - a[1].n).slice(0, 2);
  if (!top.length) return { text: tr('都歇着'), urgent: false };
  return { text: top.map(([word, g]) => tr('{n} 个{word}', { n: g.n, word })).join(' · '), urgent: top[0][1].rank <= 2 };
}

/** How many of what runs show before 「看全部」: on a real phone 12 pushed everything else two screens down. */
export const RUNNING_PREVIEW = 4;

export const runningShown = <T>(items: T[], all: boolean) => (all ? items : items.slice(0, RUNNING_PREVIEW));

type Linked = Pick<Machine, 'name' | 'status' | 'error'>;

/**
 * The line under the title. `alert` when no computer can hear you or one refused this phone.
 * A computer still being dialled is not yet away: the row under it says 正在连接 (11-21 review).
 */
export function connectionLine(machines: Linked[]): { text: string; alert: boolean } {
  const online = machines.filter((m) => m.status === 'online');
  const dialing = machines.filter((m) => m.status === 'connecting');
  const syncing = machines.filter((m) => m.status === 'syncing');
  const off = machines.length - online.length - dialing.length - syncing.length;
  const refused = machines.some((m) => m.status === 'refused');
  if (machines.length === 0) return { text: '', alert: false };
  if (online.length === 0 && syncing.length > 0) return { text: tr('正在同步会话…'), alert: refused };
  if (online.length === 0 && dialing.length > 0)
    return { text: machines.length === 1 ? tr('正在连接{name}…', { name: machines[0].name || tr('电脑') }) : tr('正在连接电脑…'), alert: refused };
  if (online.length === 0) return { text: machines.length === 1 ? tr('{name}不在线', { name: machines[0].name || tr('电脑') }) : tr('电脑都不在线'), alert: true };
  const here = online.length === 1 ? tr('{name} 在线', { name: online[0].name || tr('电脑') }) : tr('{n} 台电脑在线', { n: online.length });
  const active = syncing.length ? tr('{here} · {n} 台同步中', { here, n: syncing.length }) : here;
  return { text: off > 0 ? tr('{here} · {n} 台离线', { here: active, n: off }) : active, alert: refused };
}

/** Computers that take a row on the home screen; the rest are counted in the line and listed under 我的. */
export function offlineRows<T extends Linked>(machines: T[]): T[] {
  const off = machines.filter((m) => m.status !== 'online');
  if (off.length === machines.length) return off;
  return off.filter((m) => m.status === 'refused' || (m.status === 'syncing' && m.error));
}

/** The computer's name beside each conversation only when it tells conversations apart. */
export const namesComputer = (machines: Linked[]) => machines.filter((m) => m.status === 'online').length > 1;

const searchable = (a: Arranged) => [...a.pinned, ...a.rest, ...a.later, ...a.done, ...a.external, ...a.ended];

/** Search also covers history and message hits outside the current list. Only the user clears a selection. */
export function searchScope(a: Arranged, filter: string | null) {
  const items = searchable(a);
  const names = new Set(items.map(i => spaceName(i.m, i.c)));
  if (filter !== null) names.add(filter);
  return { filter, chips: filter === null && names.size < 2 ? [] : spaceChips(items, names) };
}

/** Every conversation, 稍后提醒, 已标记完成 and the ended ones too, narrowed to a space and to words in its title, space or directory. */
export function searchCards(a: Arranged, query: string, space: string | null): Item[] {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const paths = /[\\/]/.test(query) ? words.map(windowsPathKey) : [];
  return searchable(a).filter((i) => {
    const name = spaceName(i.m, i.c);
    if (space !== null && name !== space) return false;
    const hay = [cardTitle(i.c), name, i.c.cwd, i.c.branch].filter(Boolean).join(' ').toLowerCase();
    // Accept typed or pasted separators for the directory only. Keep all literal matches.
    const folder = paths.length && isWindowsFolder(i.c.cwd) ? windowsPathKey(i.c.cwd) : '';
    return words.every((w, n) => hay.includes(w) || (paths[n] && folder.includes(paths[n])));
  });
}
