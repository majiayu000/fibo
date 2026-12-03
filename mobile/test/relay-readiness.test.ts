import { afterEach, expect, jest, mock, test } from 'bun:test';
import { text, utf8 } from '../src/remote/bytes';
import type { Link } from '../src/remote/link';
import { respond } from '../src/remote/noise';
import { rn } from './rn';

const saved: Link[] = [];
const learned: Link[] = [];
mock.module('react-native', () => rn());
mock.module('expo-secure-store', () => ({
  getItemAsync: async () => null,
  setItemAsync: async () => undefined,
  deleteItemAsync: async () => undefined,
}));
mock.module('../src/store/machines', () => ({
  loadMachines: async () => [],
  saveMachine: async (link: Link) => { saved.push(link); },
  saveMachineRelays: async (link: Link) => { learned.push(link); return true; },
  forgetMachine: async () => undefined,
  machineId: (link: Link) => link.machine,
}));
mock.module('../src/store/quota', () => ({ forgetQuota: async () => undefined }));
const hub = await import('../src/remote/hub');

const link: Link = {
  machine: 'relay-readiness', name: 'saved computer', device: 'phone', relay: 'https://primary.invalid',
  alts: ['https://backup.invalid'], key: new Uint8Array(32), code: new Uint8Array(32),
};
const realSocket = globalThis.WebSocket;
const realFetch = globalThis.fetch;
const cached: string[][] = [];
let sockets: LocalSocket[] = [];
type Plan = {
  primary?: 'down' | 'hello' | 'events' | 'cards' | 'invalid cards' | 'refuse';
  backup?: 'down' | 'slow' | 'legacy' | 'refuse';
  replacement?: 'down';
  migration?: { relays: string[]; id?: string };
  backupMigration?: string;
  eventDuringRead?: boolean;
};
let plan: Plan = {};
type Request = { id: number; op: string; since?: number; migration?: string };

class LocalSocket {
  private channel: ReturnType<typeof respond>['channel'] | undefined;
  private stream: number | undefined;
  readonly requests: Request[] = [];
  readonly route: 'primary' | 'backup' | 'replacement';
  onopen = () => {};
  onclose?: (ev: { code: number; reason: string }) => void;
  onmessage = (_ev: { data: Uint8Array }) => {};
  closed = false;

  constructor(url: string) {
    const route = new URL(url).hostname.split('.')[0];
    if (route !== 'primary' && route !== 'backup' && route !== 'replacement') throw new Error('unexpected test URL');
    this.route = route;
    sockets.push(this);
    setTimeout(() => {
      if (this.closed) return;
      if (plan[this.route] === 'down') this.close(1012);
      else this.onopen();
    }, 0);
  }

  send(bytes: Uint8Array) {
    if (this.closed) throw new Error('fixture socket closed');
    if (!this.channel) {
      const host = respond(link.key, bytes);
      this.channel = host.channel;
      const delay = this.route === 'primary' ? 5 : plan.backup === 'slow' ? 5000 : 25;
      setTimeout(() => { if (!this.closed) this.onmessage({ data: host.answer }); }, delay);
      return;
    }
    const channel = this.channel;
    const msg = channel.open(bytes);
    if (msg.kind === 'ack') return;
    const request: Request = JSON.parse(text(msg.bytes));
    this.requests.push(request);
    setTimeout(() => {
      if (this.closed) return;
      this.onmessage({ data: channel.ack(msg.bytes.length) });
      if (this.route === 'primary' && request.op === plan.primary) return;
      const ok = this.reply(request);
      this.deliver({ id: request.id, ok });
    }, 1);
  }

  private deliver(value: unknown) {
    this.onmessage({ data: this.channel!.data(utf8(JSON.stringify(value) + '\n')) });
  }

  private reply({ id, op, since }: Request) {
    switch (op) {
      case 'hello': return {
        version: plan[this.route] === 'refuse' ? 1 : 2,
        role: 'answer', machine: { name: this.route },
        ops: this.route === 'backup' && plan.backup === 'legacy' ? ['list'] : ['cards'],
        relays: plan.migration?.relays ?? [link.relay, this.route === 'backup' ? link.alts![0] : 'https://loser.invalid'],
        relay_migration: (this.route === 'backup' ? plan.backupMigration : undefined)
          ?? (plan.migration ? plan.migration.id : this.route),
      };
      case 'events':
        this.stream = id;
        return { stream: id };
      case 'list': return { terminals: [{ id: 'legacy-card' }], spaces: [] };
      case 'cards':
        if (this.route === 'primary' && plan.primary === 'invalid cards') return { rev: 1 };
        if (this.route === 'backup' && plan.eventDuringRead) {
          if (since === undefined) this.deliver({ stream: this.stream, type: 'event' });
          else return { rev: 2, order: ['from-event'], changed: [{ id: 'from-event' }] };
        }
        return { rev: 1, order: [this.route], changed: [{ id: this.route }], spaces: [] };
      case 'relaylearned':
      case 'ping':
      case 'send': return {};
      default: throw new Error('unexpected test operation ' + op);
    }
  }

  close(code = 1000) {
    if (this.closed) return;
    this.closed = true;
    this.onclose?.({ code, reason: '' });
  }
}

async function step(ms: number) {
  for (let at = 0; at < ms; at++) {
    jest.advanceTimersByTime(1);
    for (let micro = 0; micro < 16; micro++) await Promise.resolve();
  }
}

async function start(options: Plan, links: Link[] = [link]) {
  jest.useFakeTimers();
  jest.setSystemTime(1_000_000);
  plan = options;
  sockets = [];
  saved.length = learned.length = cached.length = 0;
  globalThis.WebSocket = LocalSocket as unknown as typeof WebSocket;
  globalThis.fetch = (() => { throw new Error('fixture may not use the network'); }) as unknown as typeof fetch;
  hub.keepCardsIn({ read: () => null, write: (_, value) => cached.push(value.cards.map(card => card.id)), drop: () => {} });
  hub.stage(links);
  await hub.start();
}

afterEach(() => {
  hub.stage([]);
  for (const socket of sockets) socket.close();
  hub.keepCardsIn(null);
  globalThis.WebSocket = realSocket;
  globalThis.fetch = realFetch;
  jest.useRealTimers();
});

const machine = () => hub.getMachine(link.machine);
const cards = (socket: LocalSocket) => socket.requests.filter(r => r.op === 'cards');

for (const primary of ['hello', 'events', 'cards', 'invalid cards'] as const) {
  test(`a fast primary stalled at ${primary} cannot displace the ready backup`, async () => {
    await start({ primary });
    const sent = hub.write(link.machine, 'send', { text: 'send when online' });
    await step(20);
    expect(machine()?.status).toBe('connecting');
    expect(hub.remote(link.machine)).toBeNull();
    expect(cached).toEqual([]);
    expect(learned).toEqual([]);

    await step(530);
    await expect(sent).resolves.toEqual({});
    expect(machine()?.status).toBe('online');
    expect(machine()?.name).toBe('backup');
    expect(cached).toEqual([['backup']]);
    expect(learned.map(l => l.alts)).toEqual([link.alts]);
    const [a, b] = sockets;
    expect(a.closed).toBe(true);
    expect(a.requests.every(r => ['hello', 'events', 'cards'].includes(r.op))).toBe(true);
    expect(b.closed).toBe(false);
    expect(cards(b)).toHaveLength(1);
    expect(b.requests.find(r => r.op === 'relaylearned')?.migration).toBe('backup');
    expect(b.requests.filter(r => r.op === 'send')).toHaveLength(1);
  });
}

test('an event during the winning first snapshot causes one refresh using its revision', async () => {
  await start({ primary: 'cards', eventDuringRead: true });
  await step(100);
  const backup = sockets[1];
  expect(machine()?.cards.map(c => c.id)).toEqual(['backup']);
  expect(cards(backup).map(r => r.since)).toEqual([undefined]);

  await step(200);
  expect(machine()?.cards.map(c => c.id)).toEqual(['from-event']);
  expect(cards(backup).map(r => r.since)).toEqual([undefined, 1]);
  expect(cached).toEqual([['backup'], ['from-event']]);
});

test('an event queued by the old connection cannot refresh its replacement', async () => {
  await start({ primary: 'cards', eventDuringRead: true });
  await step(100);
  const old = sockets[1];
  expect(cards(old)).toHaveLength(1);
  await hub.forget(link.machine);
  plan = {};
  const paired = hub.pair({ ...link, device: 'replacement' });
  await step(250);
  expect(await paired).toBe(true);
  expect(machine()?.link.device).toBe('replacement');
  const winner = sockets.find(s => !s.closed)!;
  expect(cards(winner)).toHaveLength(1);
  expect(old.closed).toBe(true);
});

test('a legacy alternate can win with list', async () => {
  await start({ primary: 'down', backup: 'legacy' });
  await step(100);
  expect(machine()?.status).toBe('online');
  expect(machine()?.cards.map(c => c.id)).toEqual(['legacy-card']);
  expect(sockets[1].requests.map(r => r.op)).toContain('list');
});

test('when neither route works, keep the primary application refusal', async () => {
  await start({ primary: 'refuse', backup: 'down' });
  await step(100);
  expect(machine()?.status).toBe('refused');
  expect(machine()?.error).toMatch(/更新|Update/);
  expect(sockets.every(s => s.closed && s.requests.every(r => r.op === 'hello'))).toBe(true);
  expect(learned).toEqual([]);
});

test('an invalid initial snapshot still retries automatically when both routes fail', async () => {
  await start({ primary: 'invalid cards', backup: 'down' });
  await step(100);
  expect(machine()?.status).toBe('offline');
  expect(machine()?.error).toMatch(/会话未同步|not synced/i);
  plan = {};
  await step(1200);
  expect(machine()?.status).toBe('online');
  expect(machine()?.name).toBe('primary');
});

test('forgetting closes both the setup in progress and the slower unopened route', async () => {
  await start({ primary: 'hello', backup: 'slow' });
  await step(100);
  expect(sockets.map(s => s.closed)).toEqual([false, false]);
  await hub.forget(link.machine);
  expect(sockets.every(s => s.closed)).toBe(true);
  await step(300);
  expect(machine()).toBeUndefined();
  expect(learned).toEqual([]);
  expect(cached).toEqual([]);
});

test('a failed pairing still saves no machine', async () => {
  await start({ primary: 'down', backup: 'down' }, []);
  const pair = hub.pair(link).catch(e => e);
  await step(100);
  expect(await pair).toBeInstanceOf(Error);
  expect(saved).toEqual([]);
  expect(machine()).toBeUndefined();
});

test('a new pairing rejected by the application protocol is never saved', async () => {
  await start({ primary: 'refuse', backup: 'down' }, []);
  const attempt = hub.pair(link).catch(e => e);
  await step(100);
  const result = await attempt;
  console.log(JSON.stringify({ result: typeof result === 'boolean' ? result : String(result),
    saved: saved.map(x => x.device), status: machine()?.status }));
  expect(result).toBeInstanceOf(Error);
  expect(saved).toEqual([]);
  expect(machine()).toBeUndefined();
});

test('a refused replacement leaves the current pairing and live connection intact', async () => {
  const original = { ...link, device: 'original', relay: link.alts![0], alts: undefined };
  await start({}, [original]);
  await step(100);
  const previous = hub.remote(link.machine);
  expect(machine()?.status).toBe('online');
  expect(previous).not.toBeNull();
  plan = { primary: 'refuse' };
  const attempt = hub.pair({ ...link, device: 'replacement', alts: undefined }).catch(e => e);
  await step(100);
  const result = await attempt;
  console.log(JSON.stringify({ result: typeof result === 'boolean' ? result : String(result),
    saved: saved.map(x => x.device), device: machine()?.link.device, status: machine()?.status,
    previousStillCurrent: hub.remote(link.machine) === previous }));
  expect(result).toBeInstanceOf(Error);
  expect(saved).toEqual([]);
  expect(machine()?.link.device).toBe('original');
  expect(machine()?.status).toBe('online');
  expect(hub.remote(link.machine)).toBe(previous);
});

test('the ready alternate confirms before saving and is reused as the only live route', async () => {
  await start({ primary: 'refuse' }, []);
  const attempt = hub.pair(link);
  await step(20);
  expect(saved).toEqual([]);
  expect(machine()).toBeUndefined();
  await step(80);
  expect(await attempt).toBe(true);
  expect(saved.map(pairing => pairing.device)).toEqual([link.device]);
  expect(machine()?.status).toBe('online');
  expect(machine()?.name).toBe('backup');
  expect(sockets).toHaveLength(2);
  expect(sockets[0].closed).toBe(true);
  expect(sockets[1].closed).toBe(false);
  expect(sockets[1].requests.filter(request => request.op === 'hello')).toHaveLength(1);
  expect(sockets[1].requests.filter(request => request.op === 'cards')).toHaveLength(1);
});

for (const alternate of [false, true]) {
  test(`canceling a pending pairing closes its application handshake (${alternate ? 'two routes' : 'one route'})`, async () => {
    await start({ primary: 'hello', backup: 'slow' }, []);
    const attempt = hub.pair(alternate ? link : { ...link, alts: undefined });
    await step(20);
    expect(sockets[0]?.requests.map(request => request.op)).toEqual(['hello']);
    expect(sockets.some(socket => !socket.closed)).toBe(true);
    await hub.forget(link.machine);
    await step(5);
    expect(await attempt).toBe(false);
    expect(sockets.every(socket => socket.closed)).toBe(true);
    expect(saved).toEqual([]);
    expect(machine()).toBeUndefined();
  });
}


test('a device keeps using its old route until the saved replacement actually answers', async () => {
  const migration = { relays: link.alts!, id: 'current-move' };
  await start({ migration, backup: 'down' }, [{ ...link, alts: undefined }]);
  await step(50);
  const [old, failed] = sockets;
  const current = hub.remote(link.machine);
  expect(machine()?.status).toBe('online');
  expect(learned.map(item => item.alts)).toEqual([migration.relays]);
  const confirms = (socket: LocalSocket) => socket.requests.filter(request => request.op === 'relaylearned');
  expect(confirms(old)).toEqual([]);
  expect(failed.closed).toBe(true);
  expect(failed.requests).toEqual([]);

  plan.backup = 'refuse';
  await step(15_000);
  const refused = sockets[2];
  expect(refused.requests.map(request => request.op)).toEqual(['hello']);
  expect(refused.closed).toBe(true);
  expect(confirms(old)).toEqual([]);
  expect(hub.remote(link.machine)).toBe(current);

  plan.backup = undefined;
  plan.backupMigration = 'different-move';
  await step(15_000);
  const wrongMove = sockets[3];
  expect(wrongMove.requests.map(request => request.op)).toEqual(['hello']);
  expect(wrongMove.closed).toBe(true);
  expect(confirms(old)).toEqual([]);

  plan.backupMigration = undefined;
  await step(15_000);
  const proved = sockets[4];
  expect(proved.requests.map(request => request.op)).toEqual(['hello', 'relaylearned']);
  expect(confirms(proved).map(request => request.migration)).toEqual([migration.id]);
  expect(proved.closed).toBe(true);
  expect(old.closed).toBe(false);
  expect(hub.remote(link.machine)).toBe(current);
  expect(machine()?.cards.map(card => card.id)).toEqual(['primary']);

  await step(15_000);
  expect(sockets).toHaveLength(5);
  expect(learned).toHaveLength(1);
  expect(confirms(old)).toEqual([]);
});

test('forgetting while a migration probe connects closes it before a receipt', async () => {
  const migration = { relays: link.alts!, id: 'current-move' };
  await start({ migration, backup: 'slow' }, [{ ...link, alts: undefined }]);
  await step(50);
  const [old, probe] = sockets;
  expect(old.requests.some(request => request.op === 'relaylearned')).toBe(false);
  expect(probe.closed).toBe(false);
  await hub.forget(link.machine);
  await step(100);
  expect(probe.closed).toBe(true);
  expect(probe.requests).toEqual([]);
});

test('a retiring standby remains dialable until the phone can reach its replacement', async () => {
  const replacement = 'https://replacement.invalid';
  const migration = { relays: [link.relay, replacement], id: 'replace-standby' };
  await start({ migration, primary: 'down', replacement: 'down' });
  await step(350);
  const backup = sockets.find(socket => socket.route === 'backup' && !socket.closed)!;
  expect(machine()?.name).toBe('backup');
  expect(learned.at(-1)?.alts).toEqual([replacement, link.alts![0]]);
  expect(backup.requests.some(request => request.op === 'relaylearned')).toBe(false);

  backup.close(1012);
  await step(2500);
  const resumed = sockets.find(socket => socket.route === 'backup' && !socket.closed)!;
  expect(resumed).toBeDefined();
  expect(resumed).not.toBe(backup);
  expect(resumed.requests.some(request => request.op === 'relaylearned')).toBe(false);

  plan = { primary: 'down', backup: 'down', migration: { relays: migration.relays } };
  resumed.close(1012);
  await step(2500);
  expect(machine()?.name).toBe('replacement');
  expect(learned.at(-1)?.alts).toEqual([replacement]);
});
