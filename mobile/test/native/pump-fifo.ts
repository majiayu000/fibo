// Verifies Pump drains strictly FIFO per (machine, terminal), halts behind failed heads,
// does not block independent terminals, and omits empty `session`.
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { mock } from 'bun:test';
import type { Card } from '../../src/remote/types';
import { rn } from '../rn';

const React = await import('react');
const refs: { current: unknown }[] = [];
let refIndex = 0;
mock.module('react', () => ({
  ...React,
  useEffect: (run: () => void) => run(),
  useRef: (initial: unknown) => {
    const slot = refIndex++;
    if (!refs[slot]) refs[slot] = { current: initial };
    return refs[slot];
  },
  useSyncExternalStore: (_subscribe: unknown, get: () => unknown) => get(),
}));
mock.module('react-native', () => rn({ Platform: { OS: 'ios' } }));
const documents = mkdtempSync(join(tmpdir(), 'fibo-pump-fifo-'));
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
mock.module('expo-secure-store', () => ({
  getItemAsync: async () => null,
  setItemAsync: async () => undefined,
  deleteItemAsync: async () => undefined,
}));
mock.module('../../src/actions', () => ({ oops: () => undefined }));

const machine = { id: 'host-1', status: 'online', link: { device: 'dev-1' }, cards: [] as Partial<Card>[], ops: ['send'] };
const calls: { terminal: string; text: string; hasSession: boolean; resolve: () => void; reject: (e: Error) => void }[] = [];
mock.module('../../src/remote/hub', () => ({
  useHub: () => ({ loaded: true, machines: [machine] }),
  write(_machine: string, _op: string, fields: Record<string, unknown>) {
    return new Promise<void>((resolve, reject) => {
      calls.push({
        terminal: String(fields.terminal),
        text: String(fields.text),
        hasSession: 'session' in fields,
        resolve,
        reject,
      });
    });
  },
}));

try {
  const outbox = await import('../../src/store/outbox');
  const { Pump } = await import('../../src/remote/pump');
  const renderPump = async () => {
    refIndex = 0;
    Pump();
    await Bun.sleep(10);
  };

  const first = await outbox.enqueue({ machine: 'host-1', terminal: 't1', session: '', text: 'one', device: 'dev-1' });
  const second = await outbox.enqueue({ machine: 'host-1', terminal: 't1', session: 's1', text: 'two', device: 'dev-1' });
  const other = await outbox.enqueue({ machine: 'host-1', terminal: 't2', session: 's2', text: 'parallel', device: 'dev-1' });

  await renderPump();
  // First item for t1 AND first item for t2 start; second item for t1 MUST wait for first.
  assert.deepEqual(calls.map((c) => `${c.terminal}:${c.text}`), ['t1:one', 't2:parallel']);
  assert.equal(calls[0].hasSession, false, 'empty session must be omitted instead of sending session:""');
  assert.equal(calls[1].hasSession, true);

  // If first fails, second MUST remain blocked behind the failed head rather than overtaking it.
  calls[0].reject(new Error('network blip'));
  calls[1].resolve();
  await Bun.sleep(10);
  await renderPump();
  assert.equal(calls.length, 2, 'second item must stay blocked behind failed first item');
  assert.equal(outbox.unsent().map((u) => u.id).includes(other.id), false);

  // Retrying first delivers first, then next pump delivers second in order.
  await outbox.retry(first.id);
  await renderPump();
  assert.equal(calls.length, 3);
  assert.equal(calls[2].text, 'one');
  calls[2].resolve();
  await Bun.sleep(10);
  await renderPump();
  assert.equal(calls.length, 4);
  assert.equal(calls[3].text, 'two');
  calls[3].resolve();
  await Bun.sleep(10);
  assert.deepEqual(outbox.unsent().map((u) => u.id), []);
  assert.ok(second.id);

  // Reconnecting to a menu must not select its highlighted item with a queued Enter.
  const item = { machine: machine.id, terminal: 't1', session: 's1', device: machine.link.device };
  const held = await outbox.enqueue({ ...item, text: 'held' });
  await outbox.enqueue({ ...item, terminal: 't2', text: 'free' });
  machine.cards = [
    { id: 't1', phase: 'waiting', waiting: 'Deploy?\n1. staging\n2. production', wait_kind: 'choices' },
    { id: 't2', phase: 'waiting', waiting: 'Your reply?', wait_kind: 'free_input' },
  ];
  await renderPump();
  assert.deepEqual(calls.slice(4).map(c => c.text), ['free']);
  calls[4].resolve();
  await Bun.sleep(10);
  for (const wait_kind of ['plan', 'plan_manual', 'menu', undefined] as const) {
    const waiting = wait_kind ? 'Proceed?' : 'Deploy?\n1. staging\n2. production';
    machine.cards = [{ id: 't1', phase: 'waiting', waiting, wait_kind }];
    await renderPump();
    assert.equal(calls.length, 5);
    assert.equal(outbox.unsent()[0].id, held.id);
    assert.equal(outbox.unsent()[0].error, undefined);
  }
  machine.cards = [{ id: 't1', phase: 'waiting', waiting: '等待你的输入' }];
  await renderPump();
  assert.equal(calls[5].text, 'held');
  calls[5].resolve();
  await Bun.sleep(10);
  assert.deepEqual(outbox.unsent(), []);

  console.log(JSON.stringify({ ok: true }));
} finally {
  rmSync(documents, { recursive: true, force: true });
}
