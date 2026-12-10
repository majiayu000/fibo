// Isolated native integration checks for hub lifecycle:
// 1. AppState listener cleanup across repeated stage()/start()
// 2. transcribe() uses TRANSCRIBE_TIMEOUT_MS directly and never replays after disconnect
// 3. listed() reuses space/quiet/todo references when only cards change
// 4. follow() clears pending timers when its connection ends
// 5. forget(id) clears chatCache, sentPictures, reviewed, chatDraft and pending for one machine only
import assert from 'node:assert/strict';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { jest, mock } from 'bun:test';
import { TRANSCRIBE_TIMEOUT_MS, type Remote } from '../../src/remote/client';
import type { Link } from '../../src/remote/link';
import { rn } from '../rn';

const activeListeners = new Set<(state: string) => void>();
let removedCount = 0;
mock.module('react-native', () =>
  rn({
    Platform: { OS: 'ios' },
    AppState: {
      addEventListener: (_event: string, listener: (state: string) => void) => {
        activeListeners.add(listener);
        return {
          remove() {
            if (activeListeners.delete(listener)) removedCount++;
          },
        };
      },
    },
  }),
);

const documents = mkdtempSync(join(tmpdir(), 'fibo-hub-lifecycle-'));
class Directory {
  readonly uri: string;
  constructor(parent: string, name: string) { this.uri = join(parent, name); }
  get exists() { return existsSync(this.uri); }
  create() { mkdirSync(this.uri, { recursive: true }); }
  list() {
    if (!existsSync(this.uri)) return [];
    return readdirSync(this.uri).map((name) => new File(this, name));
  }
}
class File {
  readonly uri: string;
  constructor(parent: Directory | string, name?: string) {
    this.uri = typeof parent === 'string' ? parent : join(parent.uri, name!);
  }
  get exists() { return existsSync(this.uri); }
  create() { writeFileSync(this.uri, ''); }
  textSync() { return readFileSync(this.uri, 'utf8'); }
  async text() { return readFileSync(this.uri, 'utf8'); }
  writeSync(value: string) { writeFileSync(this.uri, value); }
  async write(value: string) { writeFileSync(this.uri, value); }
  moveSync(target: File) { writeFileSync(target.uri, readFileSync(this.uri)); rmSync(this.uri, { force: true }); }
  copySync(target: File) { copyFileSync(this.uri, target.uri); }
  delete() { rmSync(this.uri, { force: true }); }
}
mock.module('expo-file-system', () => ({ Directory, File, Paths: { document: documents } }));

const secure = new Map<string, string>();
mock.module('expo-secure-store', () => ({
  getItemAsync: async (k: string) => secure.get(k) ?? null,
  setItemAsync: async (k: string, v: string) => { secure.set(k, v); },
  deleteItemAsync: async (k: string) => { secure.delete(k); },
}));
mock.module('../../src/store/machines', () => ({
  loadMachines: async () => [],
  saveMachine: async () => undefined,
  saveMachineRelays: async () => true,
  forgetMachine: async () => undefined,
  machineId: (l: Link) => l.machine,
}));
mock.module('../../src/store/quota', () => ({ forgetQuota: async () => undefined }));

const hub = await import('../../src/remote/hub');
const { cacheChat, cachedChat } = await import('../../src/store/chatCache');
const { chatDraft, keepChatDraft } = await import('../../src/store/chatDraft');
const { addPending, beginQueuedNow, pendingFor } = await import('../../src/store/pending');
const { fileKv } = await import('../../src/store/fileKv');
const { rememberSent } = await import('../../src/store/sentPictures');

const LINK_A: Link = {
  machine: 'm1', name: 'Mac A', device: 'dev-a', relay: 'wss://a.test',
  code: new Uint8Array(32), key: new Uint8Array(32),
};
const LINK_B: Link = {
  machine: 'm2', name: 'Mac B', device: 'dev-b', relay: 'wss://b.test',
  code: new Uint8Array(32).fill(1), key: new Uint8Array(32).fill(1),
};

class MockRemote {
  readonly relay = 'wss://a.test';
  ended: { code: number; reason: string } | null = null;
  handlers: ((e: { code: number; reason: string }) => void)[] = [];
  eventHandler: ((m: { type?: string }) => void) | null = null;
  requests: { op: string; fields?: Record<string, unknown>; timeoutMs?: number }[] = [];
  listCount = 0;
  eventStreams = 0;
  cardDoing = 'step-1';
  dropOnTranscribe = false;

  async request(op: string, fields?: Record<string, unknown>, timeoutMs?: number) {
    this.requests.push({ op, fields, timeoutMs });
    if (this.ended) throw new Error('gone');
    if (op === 'hello') {
      return {
        version: 2,
        role: 'full',
        ops: ['list', 'transcribe'],
        machine: { name: 'Mac A', agent_names: { claude: 'Claude' } },
        os: 'macos',
      };
    }
    if (op === 'list') {
      this.listCount++;
      return {
        machine: { name: 'Mac A', agent_names: { claude: 'Claude' } },
        spaces: [{ id: 'sp1', name: 'Repo', cwd: '/repo' }],
        quiet: [{ id: 'q1', name: 'Quiet', cwd: '/quiet' }],
        todos: [{ id: 'td1', space: 'sp1', title: 'Task', agent: 'claude' }],
        terminals: [{ id: 't1', space: 'sp1', tab: 'tab1', cwd: '/repo', phase: 'working', doing: this.cardDoing }],
      };
    }
    if (op === 'transcribe') {
      if (this.dropOnTranscribe) {
        this.end({ code: 1012, reason: 'dropped' });
        throw new Error('dropped');
      }
      return { text: '转写结果' };
    }
    return {};
  }

  async stream(_op: string, _fields: Record<string, unknown>, onMessage: (m: { type?: string }) => void) {
    this.eventStreams++;
    this.eventHandler = onMessage;
    return { stream: 1, close: async () => undefined };
  }

  onEnded(h: (e: { code: number; reason: string }) => void) {
    if (this.ended) h(this.ended);
    else this.handlers.push(h);
  }

  close() {
    this.end({ code: 1000, reason: '' });
  }

  end(e: { code: number; reason: string }) {
    if (this.ended) return;
    this.ended = e;
    for (const h of this.handlers) h(e);
  }
}

const settle = () => new Promise((done) => setTimeout(done, 15));

const sockets: MockRemote[] = [];
try {
  // 1. AppState listener does not accumulate across repeated stage()/start()
  const dial = async () => {
    const s = new MockRemote();
    sockets.push(s);
    return s as unknown as Remote;
  };
  hub.stage([LINK_A, LINK_B], dial);
  await hub.start();
  await settle();
  assert.equal(activeListeners.size, 1, 'first start registers one AppState listener');

  hub.stage([LINK_A, LINK_B], dial);
  await hub.start();
  await settle();
  assert.equal(activeListeners.size, 1, 'second stage+start replaces the previous listener');
  assert.ok(removedCount >= 1, 'previous AppState subscription was removed');

  // Firing 'active' once triggers exactly one refresh on the active socket for m1.
  const currentA = hub.remote('m1') as unknown as MockRemote;
  const beforeLists = currentA.listCount;
  for (const listener of activeListeners) listener('active');
  await settle();
  assert.equal(currentA.listCount, beforeLists + 1, 'active event refreshes once without duplicate listeners');

  // 2. listed() reuses unchanged spaces, spaceDirs, spaceList, quietSpaces, todos and agentNames references
  const mBefore = hub.getMachine('m1')!;
  currentA.cardDoing = 'step-2';
  await hub.refresh('m1');
  const mAfter = hub.getMachine('m1')!;
  assert.notEqual(mAfter.cards, mBefore.cards, 'cards updated when doing changed');
  assert.equal(mAfter.spaces, mBefore.spaces, 'spaces reference reused');
  assert.equal(mAfter.spaceDirs, mBefore.spaceDirs, 'spaceDirs reference reused');
  assert.equal(mAfter.spaceList, mBefore.spaceList, 'spaceList reference reused');
  assert.equal(mAfter.quietSpaces, mBefore.quietSpaces, 'quietSpaces reference reused');
  assert.equal(mAfter.todos, mBefore.todos, 'todos reference reused');
  assert.equal(mAfter.agentNames, mBefore.agentNames, 'agentNames reference reused');

  // 3. transcribe() uses TRANSCRIBE_TIMEOUT_MS, omits deduplication `request` id, and does not replay on disconnect
  const okText = await hub.transcribe('m1', 'AAAA', 'zh', LINK_A.device);
  assert.equal(okText, '转写结果');
  const tReq = currentA.requests.find((r) => r.op === 'transcribe')!;
  assert.equal(tReq.timeoutMs, TRANSCRIBE_TIMEOUT_MS);
  assert.equal(tReq.fields?.request, undefined, 'transcribe must not go through write()/named()');

  currentA.dropOnTranscribe = true;
  await assert.rejects(() => hub.transcribe('m1', 'BBBB', 'zh', LINK_A.device));
  // Reconnect and ensure the failed transcribe is NOT replayed on the new socket.
  hub.reconnect('m1');
  await settle();
  const reconnectedA = hub.remote('m1') as unknown as MockRemote;
  assert.notEqual(reconnectedA, currentA);
  assert.equal(reconnectedA.requests.filter((r) => r.op === 'transcribe').length, 0, 'transcribe must not replay after reconnect');

  // 4. The same connection replaces an ended events stream without retaining its old cleanup.
  const activeHandlers = reconnectedA.handlers.length;
  const streamsBefore = reconnectedA.eventStreams;
  jest.useFakeTimers();
  try {
    for (let i = 0; i < 10; i++) {
      reconnectedA.eventHandler?.({ type: 'end' });
      jest.advanceTimersByTime(1000);
      await Promise.resolve();
    }
    assert.equal(reconnectedA.eventStreams, streamsBefore + 10, 'events stream reopened after each EOF');
    assert.equal(reconnectedA.handlers.length, activeHandlers, 'a reopened events stream does not retain another connection-end handler');
  } finally {
    jest.useRealTimers();
  }

  // 5. follow() cancels queued timers on connection end
  const beforeEndLists = reconnectedA.listCount;
  reconnectedA.eventHandler?.({ type: 'event' });
  reconnectedA.end({ code: 1012, reason: 'closed right after event' });
  await new Promise((done) => setTimeout(done, 250));
  assert.equal(reconnectedA.listCount, beforeEndLists, 'canceled follow timer must not fire after onEnded');

  // Reconnect m1 so forget('m1') sees live cards too.
  hub.reconnect('m1');
  await settle();

  // 6. forget('m1') cleans chatCache (new + legacy untagged), sentPictures, reviewed, chatDraft, pending, leaving m2 intact
  const srcPic = join(documents, 'picked.jpg');
  writeFileSync(srcPic, 'jpeg-bytes');
  cacheChat('m1', 't1', 's1', [{ seq: 1, at: 10, role: 'user', text: 'hi' }], LINK_A.device);
  // Strip `machine` from the live terminal's cache file to simulate an older app build's cache format.
  for (const name of readdirSync(join(documents, 'chat-cache'))) {
    const full = join(documents, 'chat-cache', name);
    const parsed = JSON.parse(readFileSync(full, 'utf8')) as { machine?: string; session: string; messages: unknown[]; saved: number };
    if (parsed.session === 's1') {
      delete parsed.machine;
      writeFileSync(full, JSON.stringify(parsed));
    }
  }
  cacheChat('m1', 'closed-t', 's-old', [{ seq: 1, at: 10, role: 'user', text: 'old' }], LINK_A.device);
  cacheChat('m2', 't1', 's2', [{ seq: 1, at: 10, role: 'user', text: 'keep' }], LINK_B.device);

  const picA = rememberSent('m1', 't1', 's1', ['/host/a.jpg'], [{ uri: srcPic, base64: 'AA' }]);
  const picB = rememberSent('m2', 't1', 's2', ['/host/b.jpg'], [{ uri: srcPic, base64: 'BB' }]);
  assert.ok(picA && picB);
  const sentIndexBefore = JSON.parse(readFileSync(join(documents, 'sent-pictures', 'index.json'), 'utf8')) as { machine: string; files: string[] }[];
  const copiedFileA = sentIndexBefore.find((x) => x.machine === 'm1')!.files[0];
  const copiedFileB = sentIndexBefore.find((x) => x.machine === 'm2')!.files[0];
  assert.ok(existsSync(copiedFileA));
  assert.ok(existsSync(copiedFileB));

  await fileKv.set('mooring.reviewed', JSON.stringify({
    seen: { 'm1|/repo|a.ts': '1.abc', 'm2|/repo|b.ts': '2.def' },
  }));

  const draftA = { machine: 'm1', device: LINK_A.device, terminal: 't1', session: 's1' };
  const draftB = { machine: 'm2', device: LINK_B.device, terminal: 't1', session: 's2' };
  keepChatDraft(draftA, () => ({ text: 'draft a', pictures: [] }));
  keepChatDraft(draftB, () => ({ text: 'draft b', pictures: [] }));

  addPending(draftA, { text: 'pending a', at: 100, after: 1, generation: 'g1' });
  addPending(draftB, { text: 'pending b', at: 100, after: 1, generation: 'g2' });
  const claimA = beginQueuedNow(draftA, 'turn-a');
  const claimB = beginQueuedNow(draftB, 'turn-b');
  assert.ok(claimA && claimB);

  await hub.forget('m1');

  // Verify m1 is completely purged and m2 is untouched.
  assert.equal(cachedChat('m1', 't1', LINK_A.device), null, 'm1 live terminal chatCache cleared');
  assert.equal(cachedChat('m1', 'closed-t', LINK_A.device), null, 'm1 closed terminal chatCache cleared');
  assert.equal(cachedChat('m2', 't1', LINK_B.device)?.session, 's2', 'm2 chatCache intact');

  assert.equal(existsSync(copiedFileA), false, 'm1 sent picture file deleted');
  assert.equal(existsSync(copiedFileB), true, 'm2 sent picture file kept');
  const sentIndexAfter = JSON.parse(readFileSync(join(documents, 'sent-pictures', 'index.json'), 'utf8')) as { machine: string }[];
  assert.deepEqual(sentIndexAfter.map((x) => x.machine), ['m2']);

  const reviewedAfter = JSON.parse((await fileKv.get('mooring.reviewed'))!) as { seen: Record<string, string> };
  assert.deepEqual(Object.keys(reviewedAfter.seen), ['m2|/repo|b.ts']);

  assert.equal(chatDraft(draftA).text, '', 'm1 chatDraft cleared');
  assert.equal(chatDraft(draftB).text, 'draft b', 'm2 chatDraft kept');

  assert.deepEqual(pendingFor(draftA), [], 'm1 pending cleared');
  assert.equal(pendingFor(draftB).length, 1, 'm2 pending kept');
  const reclaimedA = beginQueuedNow(draftA, 'turn-a');
  assert.ok(reclaimedA, 'm1 send-now claim was cleared by forget');
  assert.equal(beginQueuedNow(draftB, 'turn-b'), null, 'm2 send-now claim stays intact');
  reclaimedA?.();
  claimB?.();

  console.log('ok');
} finally {
  for (const s of sockets) s.close();
  hub.stage([]);
  rmSync(documents, { recursive: true, force: true });
}
