// The production hub and machine store, with controllable native storage and transport.
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { mock } from 'bun:test';
import type { Link } from '../../src/remote/link';
import type { Remote } from '../../src/remote/client';
import { rn } from '../rn';

mock.module('react-native', () => rn({ Platform: { OS: 'android' } }));
const saved = new Map<string, string>();
let hold: { started: () => void; until: Promise<void> } | undefined;
const entryWrites: string[] = [];
mock.module('expo-secure-store', () => ({
  getItemAsync: async (key: string) => saved.get(key) ?? null,
  async setItemAsync(key: string, text: string) {
    if (hold && key === 'mooring.machine.machine') {
      const writing = hold;
      hold = undefined;
      writing.started();
      await writing.until;
    }
    saved.set(key, text);
    if (key === 'mooring.machine.machine') entryWrites.push(text);
  },
  deleteItemAsync: async (key: string) => { saved.delete(key); },
}));
mock.module('../../src/store/quota', () => ({ forgetQuota: async () => undefined }));

const hub = await import('../../src/remote/hub');
const machines = await import('../../src/store/machines');
const LINK: Link = {
  machine: 'machine', name: 'Fixture computer', device: 'original-phone',
  relay: 'wss://primary.test', alts: ['wss://current.test'],
  code: new Uint8Array(32), key: new Uint8Array(32),
};

class Socket {
  ended: { code: number } | null = null;
  handlers: ((e: { code: number }) => void)[] = [];
  acknowledgments: string[] = [];

  constructor(readonly alternate: string, readonly migration?: string) {}

  async request(op: string, fields?: Record<string, unknown>): Promise<unknown> {
    if (op === 'hello') return { version: 2, ops: ['list'], relays: [LINK.relay, this.alternate], relay_migration: this.migration };
    if (op === 'list') return { terminals: [], spaces: [] };
    if (op === 'relaylearned') this.acknowledgments.push(String(fields?.migration));
    return {};
  }

  async stream() { return { stream: 1, close: async () => undefined }; }
  onEnded(f: (e: { code: number }) => void) { this.handlers.push(f); }
  close() { this.end(1000); }

  end(code: number) {
    if (this.ended) return;
    this.ended = { code };
    for (const f of this.handlers) f(this.ended);
  }
}

async function eventually(check: () => boolean) {
  for (let attempts = 0; attempts < 80 && !check(); attempts++) await Promise.resolve();
  assert.ok(check(), 'fixture state did not converge');
}

async function routePersistence() {
  await machines.saveMachine(LINK);
  const started = Promise.withResolvers<void>();
  const complete = Promise.withResolvers<void>();
  hold = { started: () => started.resolve(), until: complete.promise };
  const old = new Socket('wss://old.test', 'old-routes');
  const current = new Socket('wss://current.test');
  const steady = new Socket('wss://current.test');
  const sockets = [old, current, steady];
  hub.stage(await machines.loadMachines(), async () => {
    const r = sockets.shift();
    assert.ok(r, 'unexpected extra dial');
    return r as unknown as Remote;
  });
  try {
    await hub.start();
    await started.promise;
    await eventually(() => hub.getMachine(LINK.machine)?.status === 'online');
    old.end(1012);
    hub.reconnect(LINK.machine);
    await eventually(() => (hub.remote(LINK.machine) as unknown) === current && hub.getMachine(LINK.machine)?.status === 'online');
    const warm = hub.getMachine(LINK.machine)?.link.alts;
    assert.deepEqual(warm, LINK.alts);

    // The new Hello was processed while the previous connection's native write was still pending.
    complete.resolve();
    const disk = (await machines.loadMachines())[0].alts;
    assert.deepEqual(old.acknowledgments, [], 'the previous connection must never acknowledge the write');
    assert.deepEqual(disk, warm, 'cold storage must agree with the current connection');

    const writes = entryWrites.length;
    current.end(1012);
    hub.reconnect(LINK.machine);
    await eventually(() => (hub.remote(LINK.machine) as unknown) === steady && hub.getMachine(LINK.machine)?.status === 'online');
    await machines.loadMachines();
    assert.equal(entryWrites.length, writes, 'checking the same list must not write storage again');
    console.log(JSON.stringify({ warm, disk, oldAcknowledgments: old.acknowledgments, extraEqualWrites: entryWrites.length - writes }));
  } finally {
    complete.resolve();
    old.close();
    current.close();
    steady.close();
    hub.stage([], async () => { throw new Error('fixture finished'); });
  }
}

async function snapshotOwnership() {
  const documents = mkdtempSync(join(tmpdir(), 'fibo-hub-shelf-'));
  class Directory {
    readonly uri: string;
    constructor(parent: string, name: string) { this.uri = join(parent, name); }
    get exists() { return existsSync(this.uri); }
    create() { mkdirSync(this.uri, { recursive: true }); }
  }
  class File {
    readonly uri: string;
    constructor(parent: Directory, name: string) { this.uri = join(parent.uri, name); }
    get exists() { return existsSync(this.uri); }
    create() { writeFileSync(this.uri, ''); }
    textSync() { return readFileSync(this.uri, 'utf8'); }
    writeSync(text: string) { writeFileSync(this.uri, text); }
    delete() { rmSync(this.uri); }
  }
  mock.module('expo-file-system', () => ({ Directory, File, Paths: { document: documents } }));
  const { cardShelf } = await import('../../src/store/cardsCache');
  const filename = join(documents, 'cards-cache', LINK.machine + '.json');
  const replacement: Link = { ...LINK, device: 'replacement-phone', key: new Uint8Array(32).fill(77) };
  const shown = () => hub.getMachine(LINK.machine)?.cards.map((card) => card.id);
  const snapshot = () => ({ device: hub.getMachine(LINK.machine)?.link.device, cards: shown(), at: hub.lastSnapshotAt(LINK.machine) });
  const list = (id: string) => ({ terminals: [{ id }], spaces: [{ id: 'test-space', name: 'Fixture' }] });
  class SnapshotSocket extends Socket {
    constructor(readonly first: Promise<ReturnType<typeof list>>) { super(LINK.alts![0]); }
    override async request(op: string, fields?: Record<string, unknown>) {
      return op === 'list' ? this.first : super.request(op, fields);
    }
  }
  const first = new SnapshotSocket(Promise.resolve(list('old phone card')));
  const pending = Promise.withResolvers<ReturnType<typeof list>>();
  const paired = new SnapshotSocket(pending.promise);
  const confirmed = new SnapshotSocket(Promise.resolve(list('new phone card')));
  const startCold = async (socket = Promise.withResolvers<Remote>().promise) => {
    hub.stage(await machines.loadMachines(), () => socket);
    await hub.start();
  };
  hub.keepCardsIn(cardShelf);
  try {
    // The production shelf owns this real JSON file; only its Expo File API is adapted on this machine.
    await machines.saveMachine(LINK);
    const sockets = [first, paired];
    hub.stage(await machines.loadMachines(), async () => {
      const r = sockets.shift();
      assert.ok(r, 'unexpected extra dial');
      return r as unknown as Remote;
    });
    await hub.start();
    await eventually(() => hub.getMachine(LINK.machine)?.status === 'online');
    const oldSnapshot = readFileSync(filename, 'utf8');
    assert.deepEqual(JSON.parse(oldSnapshot).cards.map((card: { id: string }) => card.id), ['old phone card']);

    const replacing = hub.pair(replacement);
    await eventually(() => hub.getMachine(LINK.machine)?.status === 'syncing' && hub.getMachine(LINK.machine)?.link.device === replacement.device);
    assert.deepEqual(shown(), [], 're-pairing clears the warm card shelf');
    assert.equal(hub.remote(LINK.machine), paired as unknown as Remote, 'the validated socket is kept while its first snapshot is pending');
    paired.close();
    const dialAfterRestart = Promise.withResolvers<Remote>();
    await startCold(dialAfterRestart.promise);
    const beforeFirst = snapshot();
    assert.equal(beforeFirst.device, replacement.device);
    assert.deepEqual(beforeFirst.cards, [], 'a new pairing cannot adopt the old device snapshot on restart');
    assert.equal(beforeFirst.at, undefined);
    assert.equal(readFileSync(filename, 'utf8'), oldSnapshot, 'ignoring a foreign snapshot does not mutate it');

    // A response from the connection lost on restart cannot reach the new shelf.
    pending.resolve(list('superseded connection'));
    await replacing;
    dialAfterRestart.resolve(confirmed as unknown as Remote);
    await eventually(() => hub.getMachine(LINK.machine)?.status === 'online');
    const current = snapshot();
    assert.deepEqual(current.cards, ['new phone card']);
    assert.equal(JSON.parse(readFileSync(filename, 'utf8')).device, replacement.device);

    confirmed.close();
    await startCold();
    const same = snapshot();
    assert.deepEqual(same, current, 'the currently paired device keeps its own offline snapshot');

    const legacy = JSON.parse(readFileSync(filename, 'utf8'));
    delete legacy.device;
    writeFileSync(filename, JSON.stringify(legacy));
    await startCold();
    const legacyCold = snapshot();
    assert.equal(legacyCold.device, replacement.device, 'a pre-identity card file does not invalidate the pairing');
    assert.deepEqual(legacyCold.cards, []);
    assert.equal(legacyCold.at, undefined);
    assert.equal(readFileSync(filename, 'utf8'), JSON.stringify(legacy));
    console.log(JSON.stringify({ beforeFirst, current, same, legacyCold, usedFileShelf: true }));
  } finally {
    pending.resolve(list('superseded connection'));
    first.close();
    paired.close();
    confirmed.close();
    hub.stage([], async () => { throw new Error('fixture finished'); });
    hub.keepCardsIn(null);
    rmSync(documents, { recursive: true, force: true });
  }
}

if (process.argv[2] === 'snapshot') await snapshotOwnership();
else await routePersistence();
