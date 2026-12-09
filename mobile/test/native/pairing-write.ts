import { existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { mock } from 'bun:test';
import { rn } from '../rn';

const documents = mkdtempSync(join(tmpdir(), 'fibo-pairing-write-'));
class Directory {
  readonly uri: string;
  constructor(parent: string, name: string) { this.uri = join(parent, name); }
  get exists() { return existsSync(this.uri); }
  create() { mkdirSync(this.uri, { recursive: true }); }
}
class File {
  uri: string;
  constructor(parent: Directory, name: string) { this.uri = join(parent.uri, name); }
  get exists() { return existsSync(this.uri); }
  create() { writeFileSync(this.uri, ''); }
  textSync() { return readFileSync(this.uri, 'utf8'); }
  writeSync(text: string) { writeFileSync(this.uri, text); }
  moveSync(dest: File) { renameSync(this.uri, dest.uri); this.uri = dest.uri; }
  delete() { rmSync(this.uri, { force: true }); }
}
const store = new Map<string, string>();
mock.module('react-native', () => rn({ Platform: { OS: 'ios' } }));
mock.module('expo-file-system', () => ({ Directory, File, Paths: { document: documents } }));
mock.module('expo-secure-store', () => ({
  getItemAsync: async (key: string) => store.get(key) ?? null,
  setItemAsync: async (key: string, value: string) => { store.set(key, value); },
  deleteItemAsync: async (key: string) => { store.delete(key); },
}));
const hub = await import('../../src/remote/hub');

const outbox = await import('../../src/store/outbox');
async function run() {
  const first = {
    machine: 'isolated-machine', name: 'Test', device: 'old-device',
    relay: 'ws://fixture', code: new Uint8Array(32), key: new Uint8Array(32),
  };
  const second = { ...first, device: 'new-device' };
  const deliveries: string[][] = [];
  const sent = Promise.withResolvers<void>();
  hub.stage([first], async (link) => {
    let announced = '';
    const listeners: Array<(error: { code: number }) => void> = [];
    const r = {
      ended: null as { code: number } | null,
      onEnded(fn: (error: { code: number }) => void) { listeners.push(fn); },
      close() {
        if (this.ended) return;
        const end = { code: 4401 };
        this.ended = end;
        for (const listener of listeners) listener(end);
      },
      async request(op: string, fields: Record<string, unknown> = {}) {
        if (op === 'hello') {
          announced = String(fields.client);
          return { version: 2, role: 'full', ops: ['send'], machine: { name: link.name } };
        }
        if (op === 'list') return { terminals: [], spaces: [], todos: [] };
        if (op === 'send') {
          deliveries.push([announced, String(fields.request)]);
          if (link.device === first.device) {
            // The peer applied the write. The reply is lost as it disconnects.
            this.close();
            sent.resolve();
            throw new Error('reply lost');
          }
        }
        return {};
      },
      stream: async () => ({ stream: 1, close: async () => {} }),
    };
    return r as never;
  });
  try {
    await hub.start();
    await Bun.sleep(15);
    const queued = await outbox.enqueue({ machine: first.machine, terminal: 'pane', session: 'session', text: 'saved text', device: first.device });
    const original = hub.write(first.machine, 'send', { terminal: 'pane', text: 'ordinary input', request: 'same-id' })
      .then(() => false, () => true);
    await sent.promise;
    await hub.pair(second);
    const refused = await original;
    await outbox.reloadOutbox();
    const reloaded = outbox.unsent()[0].device;
    const savedRefused = await hub.write(first.machine, 'send', { request: queued.id }, { device: reloaded ?? undefined })
      .then(() => false, () => true);
    const unsupported = await hub.write(first.machine, 'stop', { request: 'unsupported' }, { capability: 'agentcontrol' })
      .then(() => false, () => true);
    await hub.write(first.machine, 'send', { request: 'new-action' });
    console.log(JSON.stringify({ first: queued.device, reloaded, refused, savedRefused, unsupported, deliveries }));
  } finally {
    hub.remote(first.machine)?.close();
    rmSync(documents, { recursive: true, force: true });
  }
}
await run();
