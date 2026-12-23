import { existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { mock } from 'bun:test';
import type { Unsent } from '../../src/store/outbox';
import { rn } from '../rn';

// Run the actual Pump and persistence code with a local counter in place of transport.
const React = await import('react');
mock.module('react', () => ({
  ...React,
  useEffect: (run: () => void) => run(),
  useRef: (value: unknown) => ({ current: value }),
  useSyncExternalStore: (_subscribe: unknown, get: () => unknown) => get(),
}));
mock.module('react-native', () => rn({ Platform: { OS: 'ios' } }));
const documents = mkdtempSync(join(tmpdir(), 'fibo-outbox-owner-'));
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
mock.module('expo-file-system', () => ({ Directory, File, Paths: { document: documents } }));
const store = new Map<string, string>();
mock.module('expo-secure-store', () => ({
  getItemAsync: async (key: string) => store.get(key) ?? null,
  setItemAsync: async (key: string, value: string) => { store.set(key, value); },
  deleteItemAsync: async (key: string) => { store.delete(key); },
}));
const notices: string[] = [];
mock.module('../../src/actions', () => ({ confirm: async () => false, oops: (notice: string) => notices.push(notice) }));

const machine = { id: 'synthetic-host', status: 'offline', link: { device: 'first-device' }, cards: [], ops: ['send'] };
const calls: { machine: string; op: string; device: string; fields: Record<string, unknown> }[] = [];
let fail = true;
mock.module('../../src/remote/hub', () => ({
  getMachine: () => machine,
  useHub: () => ({ loaded: true, machines: [machine] }),
  supports: () => false,
  async write(machine: string, op: string, fields: Record<string, unknown>, { device }: { device: string }) {
    calls.push({ machine, op, device, fields });
    if (fail) throw new Error('synthetic failure');
  },
}));

const outbox = await import('../../src/store/outbox');
const { Pump } = await import('../../src/remote/pump');
const item = { machine: machine.id, terminal: 'synthetic-pane', session: 'synthetic-conversation', device: machine.link.device };
const queued = await outbox.enqueue({ ...item, text: 'same pairing' });
const pump = async () => {
  Pump();
  await Bun.sleep(0);
  await outbox.reloadOutbox();
};

await pump();
const callsWhileOffline = calls.length;
const ownerBeforeFirstAttempt = outbox.unsent()[0]?.device;
machine.status = 'online';
await pump();
const failed = outbox.unsent()[0];
fail = false;
await outbox.retry(queued.id);
await pump();
const remainingAfterSuccess = outbox.unsent().length;

const cancelled = await outbox.enqueue({ ...item, text: 'removed before send' });
const removing = outbox.drop(cancelled.id);
await pump();
await removing;

machine.status = 'offline';
const previous = await outbox.enqueue({ ...item, text: 'previous pairing' });
const noOwner = { id: 'without-owner', ...item, at: 1, text: 'older row' };
const key = 'mooring.outbox';
// Simulate legacy Keychain storage from an older app build before file-backed KV existed.
rmSync(join(documents, 'kv', `${key}.json`), { force: true });
store.set(key, JSON.stringify({ items: [
  ...outbox.unsent(), { ...noOwner, device: undefined }, { ...noOwner, id: 'null-owner', device: null },
] }));
await outbox.reloadOutbox();
machine.link = { device: 'replacement-device' };
machine.status = 'online';
await pump();
await outbox.retry(previous.id);
await pump();

const saved = outbox.unsent().map((u: Unsent) => ({
  id: u.id === previous.id ? 'previous' : u.id, text: u.text, device: u.device === undefined ? 'missing' : u.device, error: u.error,
}));
rmSync(documents, { recursive: true, force: true });
console.log(JSON.stringify({
  callsWhileOffline, ownerBeforeFirstAttempt, firstError: failed?.error, remainingAfterSuccess, saved, notices,
  calls: calls.map((c) => ({ ...c, fields: { ...c.fields, request: c.fields.request === queued.id ? 'same-first-id' : 'unexpected-id' } })),
}));
