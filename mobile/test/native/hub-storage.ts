// The production hub and machine store, with controllable native storage and transport.
import assert from 'node:assert/strict';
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

  async request(op: string, fields?: Record<string, unknown>) {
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

await routePersistence();
