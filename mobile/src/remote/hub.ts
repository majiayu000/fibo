// Every paired machine's connection and what it last said: online or not, what this
// device may do, and its conversations. Screens read it with `useHub`; it reconnects on
// its own (1 s, doubling, at most 30 s) except when the machine refused this device; what
// each close code means is in `close.ts`. Cards of a machine that is not online are what
// it last said, not what is true now.
import { useSyncExternalStore } from 'react';
import { AppState, Platform } from 'react-native';
import { tk, tr } from '../i18n';
import { forgetChatDraft } from '../store/chatDraft';
import { forgetMachine, loadMachines, machineId, saveMachine, saveMachineRelays } from '../store/machines';
import { forgetPending } from '../store/pending';
import { forgetQuota } from '../store/quota';
import { forgetReviewed } from '../store/reviewed';
import { refreshWait } from './cards';
import { HEARTBEAT_MS, Remote, RemoteError, TRANSCRIBE_TIMEOUT_MS } from './client';
import { Close, closeOutcome } from './close';
import { deepEqual } from './equal';
import { type Link, relaysOf } from './link';
import { named, UnknownWrite, unsure } from './named';
import { type Snapshot, readSnapshot } from './snapshot';
import type { CardShelf, HelloReply, Machine, SavedCards } from './types';

export type * from './types';

export type HubState = { loaded: boolean; machines: Machine[] };

let state: HubState = { loaded: false, machines: [] };

type Dial = (link: Link) => Promise<Remote>;
let stagedDial: Dial | undefined;
let staged: Link[] | null = null;
let appStateSub: { remove?: () => void } | null = null;

function clearAppStateListener() {
  appStateSub?.remove?.();
  appStateSub = null;
}

/**
 * Screenshots only (`EXPO_PUBLIC_FIXTURE=1`, see `src/fixture.ts`): these machines instead
 * of the paired ones, reached through `d` if given. Never called in a normal build.
 */
export function stage(links: Link[], d?: Dial) {
  staged = links;
  stagedDial = d;
  // A clean hub for whoever stages it: test files share this module in one process.
  clearAppStateListener();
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
  let changed: Partial<Machine> | null = null;
  for (const key of Object.keys(patch) as (keyof Machine)[]) {
    const value = patch[key];
    const before = current[key];
    if (!deepEqual(before, value)) {
      changed ??= {};
      (changed as Record<string, unknown>)[key] = value;
    }
  }
  if (!changed) return;
  state = {
    ...state,
    machines: state.machines.map((m) => (m.id === id ? { ...m, ...changed } : m)),
  };
  listeners.forEach((l) => l());
}

const get = (id: string) => state.machines.find((m) => m.id === id);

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
  if (previous?.snapshotAt === snapshotAt && previous.cards === m.cards && previous.others === m.others
    && previous.spaces === m.spaces && previous.spaceDirs === m.spaceDirs && previous.seen === m.seen) return;
  const saved: SavedCards = { device: m.link.device, cards: m.cards, others: m.others, spaces: m.spaces, spaceDirs: m.spaceDirs, seen: m.seen, snapshotAt };
  shelved.set(id, saved);
  shelf?.write(id, saved);
}

/** Seconds since the epoch, when the machine last confirmed the conversations on this phone. */
export function lastSnapshotAt(id: string): number | undefined {
  const at = shelved.get(id)?.snapshotAt;
  return typeof at === 'number' && Number.isFinite(at) && at > 0 ? at : undefined;
}

/** The `rev` each connection last gave, what its next `cards` is relative to. */
const revs = new WeakMap<Remote, number>();

function publishSnapshot(id: string, r: Remote, read: Snapshot, updates: Partial<Machine>) {
  if (read.rev !== undefined) revs.set(r, read.rev);
  set(id, { ...updates, ...read.fields, status: 'online', error: undefined });
  shelve(id);
}

async function load(id: string, r: Remote) {
  const m = get(id);
  const rev = revs.get(r);
  const previous = m && rev !== undefined ? { rev, cards: m.cards, others: m.others } : undefined;
  const read = await readSnapshot(r, m?.ops ?? [], m?.name ?? '', previous, m);
  if (remotes.get(id) !== r) return;
  if (!read) {
    // It named a card this phone does not have: out of step, so the whole list.
    revs.delete(r);
    return load(id, r);
  }
  // Only a successful list requested after the receipt can confirm a terminal is gone.
  // Keep later receipts pending through the follow-up read, including across a failed sync.
  const opening = get(id)?.opening?.filter((t) => !m?.opening?.includes(t));
  publishSnapshot(id, r, read, { opening });
}

/** The refresh on its way for a machine, and the one that follows it if more were asked for. */
type CardFlight = { remote: Remote; done: Promise<void>; again?: Promise<void> };
const flights = new Map<string, CardFlight>();

/** Reads the list now, or once more after the read in flight: their answers would race. */
function refresh(id: string, opened?: string): Promise<void> {
  const m = get(id);
  if (m && opened && !m.opening?.includes(opened)) set(id, { opening: [...(m.opening ?? []), opened] });
  const r = remotes.get(id);
  const status = m?.status;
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

async function greet(r: Remote, device: string): Promise<HelloReply> {
  // The device id names this phone for the request ids its writes carry.
  const hello = await r.request<HelloReply>('hello', { version: 2, client: device });
  if (hello.version !== 2) throw new Error(tr('手机和电脑的 Fibo 协议不一致，请把两端更新到同一版本'));
  return hello;
}

class AppRefusal extends Error {}

function refusalText(e: unknown): string {
  return tr('电脑上的 Fibo 没接受这台手机：{why}', { why: (e as Error).message });
}

async function prepareConnection(m: Pick<Machine, 'id' | 'link' | 'name'>, r: Remote) {
  let hello: HelloReply;
  let events: ReturnType<typeof follow>;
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
  hello?: HelloReply;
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
    if (initial) publishSnapshot(id, r, initial.read, { ...details, opening: undefined });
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
  const changed = !deepEqual(alts, m.link.alts ?? []);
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
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let refreshTimer: ReturnType<typeof setTimeout> | undefined;
  r.onEnded(() => {
    if (retryTimer !== undefined) {
      clearTimeout(retryTimer);
      retryTimer = undefined;
    }
    if (refreshTimer !== undefined) {
      clearTimeout(refreshTimer);
      refreshTimer = undefined;
    }
    queued = false;
  });
  const receive = (end: boolean) => {
    if (remotes.get(id) !== r) {
      if (end) stopped = true;
      else changed = true;
      return;
    }
    if (end) {
      if (r.ended) return;
      clearTimeout(retryTimer);
      retryTimer = setTimeout(() => {
        retryTimer = undefined;
        if (!r.ended && remotes.get(id) === r) subscribe().catch(() => r.close());
      }, 1000);
      return;
    }
    if (queued) return;
    queued = true;
    refreshTimer = setTimeout(() => {
      refreshTimer = undefined;
      queued = false;
      last = Date.now();
      if (remotes.get(id) === r) refresh(id);
    }, refreshWait(Date.now(), last));
  };
  // The socket outlives individual events streams, so they share its timers and cleanup.
  const subscribe = () => r.stream('events', {}, (m) => receive(m.type === 'end'));
  return {
    opened: subscribe(),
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
        ...(Array.isArray(saved?.others) && { others: saved.others }),
        spaces: saved?.spaces ?? {},
        ...(saved?.spaceDirs && { spaceDirs: saved.spaceDirs }),
        ...(saved?.seen && { seen: saved.seen }),
      };
    }),
  };
  listeners.forEach((l) => l());
  state.machines.forEach((m) => connect(m.id));
  clearAppStateListener();
  appStateSub = AppState.addEventListener('change', (s) => {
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
export async function pair(link: Link, beforeReplace?: (previous: Machine) => Promise<boolean>): Promise<boolean> {
  const id = machineId(link);
  const attempt = new AbortController();
  cancelPairAttempt(id);
  pairingAttempts.set(id, attempt);
  let confirmed: Connection | undefined;
  try {
    confirmed = await dialConnection({ id, link, name: link.name }, attempt.signal, true);
    if (pairingAttempts.get(id) !== attempt) return false;
    const current = get(id);
    if (beforeReplace && current && (current.link.device !== link.device || !deepEqual(current.link.key, link.key))) {
      if (!await beforeReplace(current) || pairingAttempts.get(id) !== attempt) return false;
      if (!samePairing(get(id), current)) return false;
    }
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

function samePairing(m: Machine | undefined, expected: Machine) {
  return m?.id === expected.id && m.link.device === expected.link.device && deepEqual(m.link.key, expected.link.key);
}

export async function forget(id: string, expected?: Machine) {
  if (expected && !samePairing(get(id), expected)) throw new Error(tr('未能移除这台电脑，请重试'));
  // An incomplete confirmation must not recreate a forgotten machine.
  cancelPairAttempt(id);
  // Keep the live machine usable until removing its saved identity succeeds.
  await forgetMachine(id, expected?.link);
  const previous = get(id);
  const old = remotes.get(id);
  remotes.delete(id);
  old?.close();
  cancelDial(id);
  stopRetry(id);
  const quota = forgetQuota(id);
  const reviewed = forgetReviewed(id);
  const terminals = previous?.cards.map((c) => c.id);
  const device = previous?.link.device;
  const fileCaches = Platform.OS === 'web'
    ? Promise.resolve()
    : Promise.all([
        import('../store/chatCache')
          .then(({ forgetChatCache }) => forgetChatCache(id, device, terminals))
          .catch(() => undefined),
        import('../store/sentPictures')
          .then(({ forgetSentPictures }) => forgetSentPictures(id))
          .catch(() => undefined),
      ]).then(() => undefined);
  forgetChatDraft(id);
  forgetPending(id);
  shelf?.drop(id);
  shelved.delete(id);
  beats.delete(id);
  beatListeners.forEach((l) => l());
  state = { ...state, machines: state.machines.filter((m) => m.id !== id) };
  listeners.forEach((l) => l());
  await Promise.all([quota, reviewed, fileCaches]);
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

/** Subscribes to every hub state transition; prefer `useHubSelector` to filter by slice. */
export function subscribeHub(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Reads the current immutable hub snapshot for `useSyncExternalStore` selectors. */
export function getHubState(): HubState {
  return state;
}

export function useHub(): HubState {
  return useSyncExternalStore(subscribeHub, getHubState, getHubState);
}

/**
 * Sends a voice recording directly to the computer for whisper transcription with an extended
 * timeout (`TRANSCRIBE_TIMEOUT_MS`). Does not go through `write()`/`named()`, so slow local
 * inference neither triggers a 10 s `4408` disconnect nor replays duplicate whisper runs on
 * reconnect.
 */
export async function transcribe(
  machine: string,
  audio: string,
  language: string,
  device?: string,
): Promise<string> {
  const current = get(machine);
  if (!current || (device !== undefined && current.link.device !== device) || current.status !== 'online') {
    throw new RemoteError(tr('电脑没连上'));
  }
  if (!supports(current, 'transcribe')) {
    throw new RemoteError(tr(NOT_YET));
  }
  const r = remotes.get(machine);
  if (!r || r.ended) throw new RemoteError(tr('连接已断开'));
  const reply = await r.request<{ text?: unknown }>('transcribe', { audio, lang: language }, TRANSCRIBE_TIMEOUT_MS);
  return String(reply?.text ?? '');
}

/** A write named by a request id, sent again under it after a reconnect (`named.ts`). */
export function write<T = unknown>(
  machine: string,
  op: string,
  fields: Record<string, unknown>,
  options: { device?: string; capability?: string } = {},
): Promise<T> {
  const device = options.device ?? get(machine)?.link.device;
  return named<T>(() => {
    // The host's deduplication key includes this device. A new pairing cannot
    // safely replay an operation that could have taken under the previous one.
    const current = get(machine);
    if (current?.link.device !== device) throw new UnknownWrite(unsure(op));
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
