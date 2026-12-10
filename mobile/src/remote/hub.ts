// Every paired machine's connection and what it last said: online or not, what this
// device may do, and its conversations. Screens read it with `useHub`; it reconnects on
// its own (1 s, doubling, at most 30 s) except when the machine refused this device; what
// each close code means is in `close.ts`. Cards of a machine that is not online are what
// it last said, not what is true now.
import { useSyncExternalStore } from 'react';
import { AppState } from 'react-native';
import { tk, tr } from '../i18n';
import { forgetMachine, loadMachines, machineId, saveMachine, saveMachineRelays } from '../store/machines';
import { forgetQuota } from '../store/quota';
import { type CardsReply, patch, refreshWait } from './cards';
import { HEARTBEAT_MS, Remote, RemoteError } from './client';
import { named, UnknownWrite, UNSURE } from './named';
import { Close, closeOutcome } from './close';
import { type Link, relaysOf } from './link';
import type { Outcome } from './outcome';
import type { Space } from '../ui/spaces';

export type Phase = 'working' | 'waiting' | 'idle' | 'shell';

export type WaitKind = 'browser' | 'form' | 'free_input' | 'choices' | 'menu' | 'plan';

/** A terminal as `list` gives it. */
export type AgentControls = { steer: boolean; send_now: boolean; effort: boolean; suggestion?: boolean; busy_input?: 'queue' | 'steer' | null };

export type Card = {
  agent_name?: string;
  controls?: AgentControls | null;
  id: string;
  space: string;
  tab: string;
  cwd: string;
  phase: Phase;
  agent?: string | null;
  session?: string | null;
  title?: string | null;
  approval?: string | null;
  waiting?: string | null;
  wait_kind?: WaitKind | null;
  /** The desktop's state (`Status::key`) and its word; absent from hosts before 11-03. */
  status?: string | null;
  status_label?: string | null;
  /** Waiting on you or failed, counted as the desktop counts 要你处理. */
  needs_you?: boolean;
  /** It asks to be trusted with this folder before anything else; `status` says it waits. */
  trust?: { question: string; folder: string } | null;
  /** It asks whether to update itself before anything else (Codex); answer with `update`. */
  update?: { question: string } | null;
  /** The board column its host put it in (needs, running, review, done, stale); absent
   *  for shells and conversations off the board. */
  column?: string | null;
  /** An Agent runs but no conversation is tied to it, in the user's words. */
  note?: string | null;
  /** The conversation's current turn, for `outcome`. */
  turn?: string | null;
  /** open, done, deferred or abandoned. */
  outcome?: string | null;
  outcome_seen?: Outcome;
  reminder_due?: boolean;
  /** When the conversation last changed, Unix seconds. */
  updated?: number | null;
  /** The branch checked out in its directory. */
  branch?: string | null;
  /** When the turn began, Unix seconds, while its state is running. */
  running_since?: number | null;
  /** While running, what its log says it does now: 「运行 cargo test」. */
  doing?: string | null;
  workflows?: string[];
  /** The model that last answered, and its permission mode in words to show. */
  model?: string | null;
  permission?: string | null;
  permission_full?: boolean | null;
};

/** A todo you have not closed. Hosts before 11-08 send the first four fields only, and only
 *  todos nobody started. */
export type Todo = {
  agent_name?: string;
  id: string;
  space: string;
  title: string;
  agent: string;
  /** `TaskState::key` on the computer: not_started, working, settled, proven, deferred. */
  state?: string | null;
  /** Its words for that state, shown as they are. */
  state_label?: string | null;
  outcome_seen?: Outcome;
  /** What you wrote when you noted it. */
  said?: string;
  acceptance?: string[];
  /** Progress written back, oldest first. */
  notes?: { at: number; text: string }[];
  created?: number | null;
  /** The open terminal of a conversation working on it. */
  terminal?: string | null;
};

export type Machine = {
  agentNames?: Record<string, string>;
  id: string;
  link: Link;
  name: string;
  status: 'connecting' | 'syncing' | 'online' | 'offline' | 'refused';
  /** Why it is offline or refused, as people read it. */
  error?: string;
  role?: 'view' | 'answer' | 'full';
  ops: string[];
  cards: Card[];
  /** Space id to name. */
  spaces: Record<string, string>;
  /** A space's directory to its name. */
  spaceDirs?: Record<string, string>;
  /** The spaces in the computer's order, the ones put aside left out: where a new task can go. */
  spaceList?: Space[];
  /** Spaces put aside on the computer (先不管): their conversations do not come here. */
  quietSpaces?: Space[];
  todos?: Todo[];
  /** `macos` or `linux`; from hosts that speak the 11-04 contract (v2-plan.md). */
  os?: string;
  /** The host's app version, when it says. */
  appVersion?: string;
  /** Seconds since the epoch when it was last online. */
  seen?: number;
};

type State = { loaded: boolean; machines: Machine[] };

let state: State = { loaded: false, machines: [] };

type Dial = (link: Link) => Promise<Remote>;
let stagedDial: Dial | undefined;
let staged: Link[] | null = null;

/**
 * Screenshots only (`EXPO_PUBLIC_FIXTURE=1`, see `src/fixture.ts`): these machines instead
 * of the paired ones, reached through `d` if given. Never called in a normal build.
 */
export function stage(links: Link[], d?: Dial) {
  staged = links;
  stagedDial = d;
  // A clean hub for whoever stages it: test files share this module in one process.
  state = { ...state, loaded: false, machines: [] };
  remotes.clear();
  beats.clear();
  for (const id of dialing.keys()) cancelDial(id);
  for (const id of pairingAttempts.keys()) cancelPairAttempt(id);
  flights.clear();
  shelved.clear();
  for (const id of [...retry.keys()]) stopRetry(id);
}
const listeners = new Set<() => void>();
// Only the computer details subscribe to latency; a heartbeat does not redraw every page.
const beats = new Map<string, { latency: number; seen: number }>();
const beatListeners = new Set<() => void>();
export function useLatency(id: string) {
  return useSyncExternalStore((l) => { beatListeners.add(l); return () => { beatListeners.delete(l); }; }, () => beats.get(id)?.latency);
}
const remotes = new Map<string, Remote>();
const retry = new Map<string, { delay: number; timer?: ReturnType<typeof setTimeout> }>();
/** The dial in flight for a machine: one at a time, and one that is no longer wanted closes. */
const dialing = new Map<string, AbortController>();
// A newer confirmation for this host replaces an attempt still proving its link.
const pairingAttempts = new Map<string, AbortController>();

function cancelDial(id: string) {
  const dial = dialing.get(id);
  dialing.delete(id);
  dial?.abort();
}

function cancelPairAttempt(id: string) {
  const attempt = pairingAttempts.get(id);
  pairingAttempts.delete(id);
  attempt?.abort();
}

/** Stops any waiting retry, and starts the backoff over. */
function stopRetry(id: string) {
  const r = retry.get(id);
  if (r?.timer) clearTimeout(r.timer);
  retry.delete(id);
}

function set(id: string, patch: Partial<Machine>) {
  const current = get(id);
  if (!current) return;
  const changed = Object.fromEntries(Object.entries(patch).filter(([key, value]) => {
    const before = current[key as keyof Machine];
    return !Object.is(before, value) && JSON.stringify(before) !== JSON.stringify(value);
  }));
  if (!Object.keys(changed).length) return;
  state = {
    ...state,
    machines: state.machines.map((m) => (m.id === id ? { ...m, ...changed } : m)),
  };
  listeners.forEach((l) => l());
}

const get = (id: string) => state.machines.find((m) => m.id === id);

/** What a computer last listed, kept on this phone: at a cold start with the computer away
 *  its rows show as 「断开前：…」 instead of an empty home screen. */
export type SavedCards = Pick<Machine, 'cards' | 'spaces' | 'spaceDirs' | 'seen'> & { device: string; snapshotAt?: number };
export type CardShelf = { read: (id: string) => SavedCards | null; write: (id: string, saved: SavedCards) => void; drop: (id: string) => void };
let shelf: CardShelf | null = null;
/** The last confirmed snapshot per machine, outside the state that redraws the screens. */
const shelved = new Map<string, SavedCards>();

/** Where the lists are kept; the root layout passes the file-backed one, tests their own. */
export function keepCardsIn(s: CardShelf | null) {
  shelf = s;
  shelved.clear();
}

function shelve(id: string) {
  const m = get(id);
  if (!m || m.status !== 'online') return;
  const snapshotAt = Math.floor(Date.now() / 1000);
  const previous = shelved.get(id);
  // The hub keeps the same references for equal cards and workspace names.
  if (previous?.snapshotAt === snapshotAt && previous.cards === m.cards
    && previous.spaces === m.spaces && previous.spaceDirs === m.spaceDirs && previous.seen === m.seen) return;
  const saved: SavedCards = { device: m.link.device, cards: m.cards, spaces: m.spaces, spaceDirs: m.spaceDirs, seen: m.seen, snapshotAt };
  shelved.set(id, saved);
  shelf?.write(id, saved);
}

/** Seconds since the epoch, when the machine last confirmed the conversations on this phone. */
export function lastSnapshotAt(id: string): number | undefined {
  const at = shelved.get(id)?.snapshotAt;
  return typeof at === 'number' && Number.isFinite(at) && at > 0 ? at : undefined;
}

/** What `spaces` says, as a machine keeps it; only when the reply says it. */
function listed(list: { spaces?: any[]; quiet?: any[] | null; todos?: Todo[]; machine?: { name?: string; agent_names?: Record<string, string> } }, name: string): Partial<Machine> {
  return {
    ...(list.spaces && {
      spaces: Object.fromEntries(list.spaces.map((s: any) => [s.id, s.name])),
      spaceDirs: Object.fromEntries(list.spaces.filter((s: any) => s.cwd).map((s: any) => [s.cwd, s.name])),
      spaceList: list.spaces.map((s: any) => ({ id: String(s.id), name: String(s.name ?? ''), cwd: String(s.cwd ?? '') })),
    }),
    ...(Array.isArray(list.quiet) && { quietSpaces: list.quiet.map((s: any) => ({ id: String(s.id), name: String(s.name ?? ''), cwd: String(s.cwd ?? '') })) }),
    ...(list.todos && { todos: list.todos }),
    name: list.machine?.name || name,
    ...(list.machine && { agentNames: list.machine.agent_names ?? {} }),
  };
}

/** The `rev` each connection last gave, what its next `cards` is relative to. */
const revs = new WeakMap<Remote, number>();

type Snapshot = { fields: Partial<Machine>; rev?: number };

/** Reads and validates without publishing: every candidate may do this before it wins. */
async function readSnapshot(
  r: Remote,
  ops: string[],
  name: string,
  previous?: { rev: number; cards: Card[] },
): Promise<Snapshot | null> {
  if (!ops.includes('cards')) {
    const list = await r.request('list');
    if (!Array.isArray(list.terminals)) throw new Error('invalid list response');
    return { fields: { cards: list.terminals, ...listed({ ...list, spaces: list.spaces ?? [], todos: list.todos ?? [] }, name) } };
  }
  const reply: CardsReply<Card> & Parameters<typeof listed>[0] = await r.request('cards', previous ? { since: previous.rev } : {});
  if (!Number.isSafeInteger(reply.rev) || reply.rev < 1 || (!previous && !Array.isArray(reply.order))) {
    throw new Error('invalid cards response');
  }
  const cards = patch(previous?.cards ?? [], reply);
  if (!cards) {
    if (!previous) throw new Error('invalid full cards response');
    return null;
  }
  return { rev: reply.rev, fields: { cards, ...listed(reply, name) } };
}

function publishSnapshot(id: string, r: Remote, read: Snapshot, hello?: Partial<Machine>) {
  if (read.rev !== undefined) revs.set(r, read.rev);
  set(id, { ...hello, ...read.fields, status: 'online', error: undefined });
  shelve(id);
}

async function load(id: string, r: Remote) {
  const m = get(id);
  const rev = revs.get(r);
  const previous = m && rev !== undefined ? { rev, cards: m.cards } : undefined;
  const read = await readSnapshot(r, m?.ops ?? [], m?.name ?? '', previous);
  if (remotes.get(id) !== r) return;
  if (!read) {
    // It named a card this phone does not have: out of step, so the whole list.
    revs.delete(r);
    return load(id, r);
  }
  publishSnapshot(id, r, read);
}

/** The refresh on its way for a machine, and the one that follows it if more were asked for. */
type CardFlight = { remote: Remote; done: Promise<void>; again?: Promise<void> };
const flights = new Map<string, CardFlight>();

/** Reads the list now, or once more after the read in flight: their answers would race. */
function refresh(id: string): Promise<void> {
  const r = remotes.get(id);
  const status = get(id)?.status;
  if (!r || (status !== 'syncing' && status !== 'online')) return Promise.resolve();
  const flying = flights.get(id);
  if (flying?.remote === r) return (flying.again ??= flying.done.then(() => refresh(id)));
  const flight: CardFlight = {
    remote: r,
    done: load(id, r)
      .catch(() => {
        if (remotes.get(id) === r) set(id, { status: 'syncing', error: tr('会话未同步，请稍后重试') });
      })
      .finally(() => {
        if (flights.get(id) === flight) flights.delete(id);
      }),
  };
  flights.set(id, flight);
  return flight.done;
}

async function greet(r: Remote, device: string) {
  // The device id names this phone for the request ids its writes carry.
  const hello = await r.request('hello', { version: 2, client: device });
  if (hello.version !== 2) throw new Error(tr('手机和电脑的 Fibo 协议不一致，请把两端更新到同一版本'));
  return hello;
}

class AppRefusal extends Error {}

function refusalText(e: unknown): string {
  return tr('电脑上的 Fibo 没接受这台手机：{why}', { why: (e as Error).message });
}

async function prepareConnection(m: Pick<Machine, 'id' | 'link' | 'name'>, r: Remote) {
  let hello;
  let events;
  try {
    hello = await greet(r, m.link.device);
    events = follow(m.id, r);
    await events.opened;
  } catch (e) {
    throw new AppRefusal(refusalText(e));
  }
  try {
    const read = await readSnapshot(r, hello.ops ?? [], hello.machine?.name || m.name);
    if (read) return { hello, events, read };
  } catch {
    // An invalid or refused snapshot is not an admission denial. Try another route.
  }
  throw new RemoteError(tr('会话未同步，请稍后重试'));
}

type Connection = {
  remote: Remote;
  hello?: Awaited<ReturnType<typeof greet>>;
  initial?: Awaited<ReturnType<typeof prepareConnection>>;
};

async function dialConnection(m: Pick<Machine, 'id' | 'link' | 'name'>, signal: AbortSignal, verifyPair = false): Promise<Connection> {
  if (!stagedDial && relaysOf(m.link).length > 1) {
    const ready = await Remote.connectReady(m.link, (r) => prepareConnection(m, r), signal);
    return { remote: ready.remote, initial: ready.value };
  }
  const remote = await (stagedDial ? stagedDial(m.link) : Remote.connect(m.link, undefined, signal));
  if (!verifyPair) return { remote };
  const close = () => remote.close();
  signal.addEventListener('abort', close, { once: true });
  try {
    if (signal.aborted) throw new RemoteError(tr('连接已断开'));
    return { remote, hello: await greet(remote, m.link.device) };
  } catch (e) {
    if (!remote.ended) close();
    throw e;
  } finally {
    signal.removeEventListener('abort', close);
  }
}

async function connect(id: string, confirmed?: Connection) {
  const m = get(id);
  // A machine has one connection: every caller (a timer, coming to the foreground, 重试) gets
  // the one there is, or the one on its way.
  if (!m || remotes.has(id) || dialing.has(id)) {
    confirmed?.remote.close();
    return;
  }
  const pending = retry.get(id);
  if (pending?.timer) clearTimeout(pending.timer);
  if (pending) pending.timer = undefined;
  const turn = new AbortController();
  dialing.set(id, turn);
  set(id, { status: 'connecting', error: undefined });
  let connection: Connection;
  try {
    connection = confirmed ?? await dialConnection(m, turn.signal);
  } catch (e) {
    if (dialing.get(id) !== turn) return;
    dialing.delete(id);
    if (e instanceof AppRefusal) {
      stopRetry(id);
      set(id, { status: 'refused', error: e.message });
    } else {
      ended(id, (e as RemoteError).code, (e as Error).message, (e as RemoteError).reason);
    }
    return;
  }
  const { remote: r, initial } = connection;
  // Removed or paired again while dialing: this one is nobody's.
  if (dialing.get(id) !== turn) {
    r.close();
    return;
  }
  dialing.delete(id);
  remotes.set(id, r);
  // What the machine answered when it turned this phone away after the handshake.
  let refusal: string | undefined;
  r.onEnded((e) => {
    // Only the current connection's end says anything about the machine.
    if (remotes.get(id) !== r) return;
    remotes.delete(id);
    if (refusal) {
      stopRetry(id);
      set(id, { status: 'refused', error: refusal });
    } else ended(id, e.code, undefined, e.reason);
  });
  try {
    const hello = initial?.hello ?? connection.hello ?? await greet(r, m.link.device);
    if (remotes.get(id) !== r) return;
    const learn = learnRelays(id, r, hello.relays, hello.relay_migration);
    const beat = setInterval(() => {
      if (r.ended) clearInterval(beat);
      else {
        ping(id, r);
        learn?.();
        void refresh(id);
      }
    }, HEARTBEAT_MS);
    r.onEnded(() => clearInterval(beat));
    retry.delete(id);
    const details: Partial<Machine> = {
      status: 'syncing',
      role: hello.role,
      ops: hello.ops ?? [],
      name: hello.machine?.name || m.name,
      agentNames: hello.machine?.agent_names ?? {},
      os: typeof hello.os === 'string' ? hello.os : undefined,
      appVersion: typeof hello.app_version === 'string' ? hello.app_version : undefined,
      seen: Date.now() / 1000,
    };
    if (initial) publishSnapshot(id, r, initial.read, details);
    learn?.();
    if (!initial) set(id, details);
    ping(id, r);
    if (initial) {
      initial.events.flush();
    } else {
      await follow(id, r).opened;
      await refresh(id);
    }
  } catch (e) {
    // The connection still up means the machine itself said no: say what it said, not
    // that the network is down.
    if (!r.ended) refusal = refusalText(e);
    r.close();
  }
}

/** The relays the machine says it is on, kept with its pairing for the next dial. */
function learnRelays(id: string, r: Remote, relays: unknown, migration: unknown) {
  const m = get(id);
  if (!m || !Array.isArray(relays)) return;
  const routes = relays.filter((route): route is string => typeof route === 'string' && !!route);
  // The active old route may still be the only way to reconnect during this move.
  const dialable = typeof migration === 'string' && !routes.includes(r.relay) ? [...routes, r.relay] : routes;
  const alts = dialable.filter((route) => route !== m.link.relay);
  const changed = JSON.stringify(alts) !== JSON.stringify(m.link.alts ?? []);
  // Even an equal list must repair a late save started by the previous connection.
  const link = { ...m.link, alts };
  const confirm = relayConfirmation(id, r, link, routes, migration);
  let saved = false;
  let finished = false;
  let inFlight = false;
  const attempt = async () => {
    if (!saved) {
      saved = await saveMachineRelays(link);
      if (!saved) {
        finished = true;
        return;
      }
      if (changed && remotes.get(id) === r) set(id, { link });
    }
    if (remotes.get(id) !== r) return;
    await confirm?.();
    finished = true;
  };
  // A brief failure must not strand this move while its connection stays healthy.
  return () => {
    if (finished || inFlight || remotes.get(id) !== r) return;
    inFlight = true;
    void attempt().catch(() => undefined).finally(() => { inFlight = false; });
  };
}

/** A retiring route can teach the new addresses. The receipt must travel on a retained route. */
function relayConfirmation(id: string, current: Remote, link: Link, routes: string[], migration: unknown) {
  const [relay, ...alts] = routes;
  if (!relay || typeof migration !== 'string') return;
  if (routes.includes(current.relay)) return () => current.request('relaylearned', { migration });

  const lifetime = new AbortController();
  const { signal } = lifetime;
  current.onEnded(() => lifetime.abort());
  return async () => {
    const { remote: probe } = await Remote.connectReady({ ...link, relay, alts }, async (remote) => {
      const hello = await greet(remote, link.device);
      if (hello.relay_migration !== migration) throw new RemoteError('relay migration changed');
    }, signal);
    const close = () => probe.close();
    signal.addEventListener('abort', close, { once: true });
    try {
      if (!signal.aborted && remotes.get(id) === current) {
        await probe.request('relaylearned', { migration });
      }
    } finally {
      signal.removeEventListener('abort', close);
      if (!probe.ended) close();
    }
  };
}

/** The heartbeat, timed: the phone's own measure of the link's latency. */
function ping(id: string, r: Remote) {
  const sent = Date.now();
  r.request('ping')
    .then(() => {
      if (remotes.get(id) !== r) return;
      const latency = Date.now() - sent;
      const changed = beats.get(id)?.latency !== latency;
      beats.set(id, { latency, seen: Date.now() / 1000 });
      if (changed) beatListeners.forEach((l) => l());
    })
    .catch(() => undefined);
}

/** The connection is down: shown by its close code, and tried again unless refused. */
function ended(id: string, code: number | undefined, fallback?: string, reason?: string) {
  if (!get(id)) return;
  const o = closeOutcome(code, reason);
  // Without a code, what the connection said (a timeout, a bad handshake) says more.
  set(id, { status: o.status, error: code === undefined && fallback ? fallback : o.text, seen: beats.get(id)?.seen ?? get(id)?.seen });
  if (o.retry === 'now') {
    stopRetry(id);
    connect(id);
  } else if (o.retry === 'later') later(id, code === Close.KICKED ? 60_000 : 1000);
}

/** Follows changes before the first read, including those arriving before a dial wins. */
function follow(id: string, r: Remote) {
  let queued = false;
  let last = 0;
  let changed = false;
  let stopped = false;
  const receive = (end: boolean) => {
    if (remotes.get(id) !== r) {
      if (end) stopped = true;
      else changed = true;
      return;
    }
    if (end) {
      if (r.ended) return;
      setTimeout(() => {
        if (!r.ended && remotes.get(id) === r) follow(id, r).opened.catch(() => r.close());
      }, 1000);
      return;
    }
    if (queued) return;
    queued = true;
    setTimeout(() => {
      queued = false;
      last = Date.now();
      if (remotes.get(id) === r) refresh(id);
    }, refreshWait(Date.now(), last));
  };
  const opened = r.stream('events', {}, (m) => receive(m.type === 'end'));
  return {
    opened,
    flush() {
      if (stopped) receive(true);
      if (changed) receive(false);
    },
  };
}

function later(id: string, initialMs = 1000) {
  const existing = retry.get(id);
  const r = existing ?? { delay: initialMs };
  if (r.delay < initialMs) r.delay = initialMs;
  if (r.timer) clearTimeout(r.timer);
  r.timer = setTimeout(() => connect(id), r.delay);
  const ceiling = Math.max(30_000, initialMs * 5);
  r.delay = Math.min(r.delay * 2, ceiling);
  retry.set(id, r);
}

export async function start() {
  if (state.loaded) return;
  const links = staged ?? (await loadMachines());
  state = {
    loaded: true,
    machines: links.map((link) => {
      const id = machineId(link);
      let saved: SavedCards | null = null;
      try {
        saved = shelf?.read(id) ?? null;
      } catch {
        // An unreadable copy is no copy: the computer's next list replaces it.
      }
      // A new pairing starts cold even if the previous pairing left a file for this machine.
      if (!saved?.device || saved.device !== link.device || !Array.isArray(saved.cards)) saved = null;
      if (saved) shelved.set(id, saved);
      return {
        id,
        link,
        name: link.name,
        status: 'offline' as const,
        ops: [],
        cards: saved?.cards ?? [],
        spaces: saved?.spaces ?? {},
        ...(saved?.spaceDirs && { spaceDirs: saved.spaceDirs }),
        ...(saved?.seen && { seen: saved.seen }),
      };
    }),
  };
  listeners.forEach((l) => l());
  state.machines.forEach((m) => connect(m.id));
  AppState.addEventListener('change', (s) => {
    if (s !== 'active') return;
    // Back from the background: anything that dropped meanwhile tries again now.
    for (const m of state.machines) {
      if (m.status === 'offline') {
        stopRetry(m.id);
        connect(m.id);
      } else if (m.status === 'online' || m.status === 'syncing') refresh(m.id);
    }
  });
}

/** Pairs with `link`: saved once the host accepts the mobile protocol. */
export async function pair(link: Link): Promise<boolean> {
  const id = machineId(link);
  const attempt = new AbortController();
  cancelPairAttempt(id);
  pairingAttempts.set(id, attempt);
  let confirmed: Connection | undefined;
  try {
    confirmed = await dialConnection({ id, link, name: link.name }, attempt.signal, true);
    if (pairingAttempts.get(id) !== attempt) return false;
    // A verified attempt already saving completes in storage order. A later
    // verified attempt can then replace it without splitting live and saved state.
    await saveMachine(link);
    const previous = get(id);
    const old = remotes.get(id);
    remotes.delete(id);
    old?.close();
    cancelDial(id);
    stopRetry(id);
    shelved.delete(id);
    // It is still the same computer, but a heartbeat belongs to the pairing that measured it.
    const clearedHeartbeat = previous?.link.device !== link.device && beats.delete(id);
    const fresh: Machine = { id, link, name: link.name, status: 'offline', ops: [], cards: [], spaces: {} };
    state = {
      ...state,
      machines: previous
        ? state.machines.map((m) => (m.id === id ? fresh : m))
        : [...state.machines, fresh],
    };
    if (clearedHeartbeat) beatListeners.forEach((l) => l());
    listeners.forEach((l) => l());
    const connection = confirmed;
    confirmed = undefined;
    await connect(id, connection);
    return true;
  } catch (e) {
    if (pairingAttempts.get(id) !== attempt) return false;
    throw e;
  } finally {
    confirmed?.remote.close();
    if (pairingAttempts.get(id) === attempt) pairingAttempts.delete(id);
  }
}

export async function forget(id: string) {
  // An incomplete confirmation must not recreate a forgotten machine.
  cancelPairAttempt(id);
  // Keep the live machine usable until removing its saved identity succeeds.
  await forgetMachine(id);
  const old = remotes.get(id);
  remotes.delete(id);
  old?.close();
  cancelDial(id);
  stopRetry(id);
  const quota = forgetQuota(id);
  shelf?.drop(id);
  shelved.delete(id);
  beats.delete(id);
  beatListeners.forEach((l) => l());
  state = { ...state, machines: state.machines.filter((m) => m.id !== id) };
  listeners.forEach((l) => l());
  await quota;
}

export function reconnect(id: string) {
  stopRetry(id);
  if (get(id)?.status === 'syncing') void refresh(id);
  else connect(id);
}

/** Whether the machine offers `op` to this phone (its `hello` lists it). */
export const supports = (m: Machine | undefined, op: string) => !!m && m.status === 'online' && m.ops.includes(op);

/** Fields of the 11-04 contract on old ops (answer `always`, chat `tools`, open `agent`):
 * a host that says its `os` in hello speaks it; an older one would drop them silently. */
export const speaksV2 = (m: Machine | undefined) => !!m?.os;

/** What a screen says instead of its data when the machine lacks the op; a key: show it as `tr(NOT_YET)`. */
export const NOT_YET = tk('这台电脑的 Fibo 还不支持，更新后可用');

export const getMachine = get;

/** The live connection to a machine, for one-off requests; `null` while it is down. */
export const remote = (id: string) => remotes.get(id) ?? null;

/** Show the live route when online and the saved address while disconnected. */
export const relayFor = (m: Machine) =>
  (m.status === 'online' ? remote(m.id)?.relay : undefined) ?? m.link.relay;

export { refresh };

export function useHub(): State {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => state,
  );
}

/** A write named by a request id, sent again under it after a reconnect (`named.ts`). */
export function write(
  machine: string,
  op: string,
  fields: Record<string, unknown>,
  options: { device?: string; capability?: string } = {},
) {
  const device = options.device ?? get(machine)?.link.device;
  return named(() => {
    // The host's deduplication key includes this device. A new pairing cannot
    // safely replay an operation that could have taken under the previous one.
    const current = get(machine);
    if (current?.link.device !== device) throw new UnknownWrite(tr(UNSURE));
    const link = remotes.get(machine);
    if (current?.status !== 'online') return undefined;
    if (options.capability && link && !link.ended) {
      if (!supports(current, options.capability)) {
        if (options.capability === 'openworktree') throw new UnknownWrite(tr(NOT_YET));
        throw new RemoteError(tr('这台电脑的 Fibo 还不支持，更新后可用'));
      }
    }
    return link;
  }, op, fields);
}
