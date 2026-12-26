// One connection to a machine, whatever calls for it. On a real phone `fibo remote --status`
// showed three for one device and its log bursts of twenty: a dial in flight was invisible to
// the guard, and a timer forgotten by `retry.delete` fired anyway, so each lost connection came
// back as many.
import { afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { UnknownWrite } from '../src/remote/named';
import { rn } from './rn';

let onAppState: ((s: string) => void) | null = null;
mock.module('react-native', () =>
  rn({
    AppState: {
      addEventListener: (_: string, f: (s: string) => void) => {
        onAppState = f;
        return { remove() {} };
      },
    },
  }),
);
let forgetFailure = false;
const saved: any[] = [];
let savePair = async (l: any) => { saved.push(l); };
let persistRelays = async (link: any) => { saved.push(link); return true; };
mock.module('../src/store/machines', () => ({
  loadMachines: async () => [],
  saveMachine: (l: any) => savePair(l),
  saveMachineRelays: (link: any) => persistRelays(link),
  forgetMachine: async () => { if (forgetFailure) throw new Error('Keychain delete failed'); },
  machineId: (l: any) => l.machine,
}));
mock.module('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {}, deleteItemAsync: async () => {} }));
mock.module('../src/store/quota', () => ({ forgetQuota: async () => undefined }));

const hub = await import('../src/remote/hub');

/** A connection a fake relay hands out; `end` is its socket closing. */
let protocolVersion = 2;
let helloOps = ['send'];
let helloRelays: string[] | undefined;
let helloMigration: string | undefined;
class Fake {
  readonly relay = 'ws://x';
  ended: any = null;
  closed = false;
  handlers: ((e: any) => void)[] = [];
  lists = 0;
  learned: string[] = [];
  learn?: () => Promise<void>;
  approvals: Record<string, unknown>[] = [];
  dropApprovalReply = false;
  async request(op: string, fields?: Record<string, unknown>) {
    if (this.ended) throw new Error('gone');
    if (op === 'hello') return { version: protocolVersion, role: 'full', ops: helloOps, machine: { name: 'mac' }, os: 'macos', relays: helloRelays, relay_migration: helloMigration };
    if (op === 'list') { this.lists++; return { terminals: [], spaces: [] }; }
    if (op === 'relaylearned' && typeof fields?.migration === 'string') {
      this.learned.push(fields.migration);
      await this.learn?.();
    }
    if (op === 'answer' && fields) {
      this.approvals.push(fields);
      if (this.dropApprovalReply) {
        this.end({ code: 1012, reason: 'lost reply' });
        throw new Error('gone');
      }
    }
    return {};
  }
  async stream() {
    return { stream: 1, close: async () => undefined };
  }
  onEnded(h: (e: any) => void) {
    if (this.ended) h(this.ended);
    else this.handlers.push(h);
  }
  close() {
    this.closed = true;
    this.end({ code: 1000, reason: '' });
  }
  end(e: any) {
    if (this.ended) return;
    this.ended = e;
    for (const h of this.handlers) h(e);
  }
}

/** Every dial goes through here: held until released, like a relay waiting on its machine. */
let dials: { link: any; resolve: (r: Fake) => void; reject: (e: any) => void; socket?: Fake }[] = [];
const live = () => dials.filter((d) => d.socket && !d.socket.ended).length;
const settle = () => new Promise((done) => setTimeout(done, 5));
async function answerAll() {
  for (const d of dials.filter((d) => !d.socket)) {
    d.socket = new Fake();
    d.resolve(d.socket);
  }
  await settle();
}
async function failAll() {
  for (const d of dials.filter((d) => !d.socket)) {
    d.socket = new Fake();
    d.socket.ended = {};
    d.reject(Object.assign(new Error('down'), { code: 1012 }));
  }
  await settle();
}

const LINK = { machine: 'm1', name: 'mac', device: 'phone', relay: 'ws://x', code: new Uint8Array(32), key: new Uint8Array(32) } as any;
const started = (async () => {
  hub.stage([LINK], (link: any) => new Promise((resolve, reject) => dials.push({ link, resolve: resolve as any, reject })));
  await hub.start();
})();

beforeEach(async () => {
  await started;
  await settle();
  // Whatever the last test left: a clean, online, single connection, no timers.
  hub.reconnect('m1');
  await answerAll();
  for (const d of dials) d.socket?.end({ code: 1012, reason: '' });
  await settle();
  hub.reconnect('m1');
  dials = dials.filter((d) => !d.socket);
  await answerAll();
  await settle();
});
afterEach(() => {
  for (const d of dials) d.socket?.close();
});

test('an older snapshot cannot end the wait for a just-opened terminal', async () => {
  const socket = dials.at(-1)!.socket!;
  const request = socket.request.bind(socket);
  const first = Promise.withResolvers<void>();
  const next = Promise.withResolvers<void>();
  let reads = 0;
  socket.request = async (op, fields) => {
    if (op === 'list') await (++reads === 1 ? first : next).promise;
    return request(op, fields);
  };
  const older = hub.refresh('m1');
  const a = hub.refresh('m1', 'a');
  const b = hub.refresh('m1', 'b');
  expect(hub.getMachine('m1')?.opening).toEqual(['a', 'b']);
  first.resolve();
  await older;
  expect(hub.getMachine('m1')?.opening).toEqual(['a', 'b']);
  next.resolve();
  await Promise.all([a, b]);
  expect(reads).toBe(2);
  expect(hub.getMachine('m1')?.opening).toEqual([]);
  socket.request = async () => { throw new Error('lost'); };
  await hub.refresh('m1', 'c');
  expect(hub.getMachine('m1')).toMatchObject({ status: 'syncing', opening: ['c'] });
  socket.request = request;
  await hub.refresh('m1');
  expect(hub.getMachine('m1')).toMatchObject({ status: 'online', opening: [] });
});

test('coming back, retrying and a timer while a dial is on its way dial once', async () => {
  const before = dials.length;
  dials[dials.length - 1].socket!.end({ code: 1012, reason: 'machine left' });
  await settle();
  // Backing off now. Foreground and 重试 both call while the first dial is out.
  onAppState!('active');
  await settle();
  hub.reconnect('m1');
  onAppState!('active');
  await settle();
  expect(dials.length).toBe(before + 1);
  await answerAll();
  expect(live()).toBe(1);
  expect(hub.getMachine('m1')?.status).toBe('online');
});

test('a backoff timer replaced by a foreground dial does not fire later', async () => {
  const before = dials.length;
  dials[dials.length - 1].socket!.end({ code: 1012, reason: '' });
  await settle();
  // The 1-second timer is armed; coming back dials now and must cancel it.
  onAppState!('active');
  await settle();
  await answerAll();
  expect(dials.length).toBe(before + 1);
  await new Promise((done) => setTimeout(done, 1100));
  expect(dials.length).toBe(before + 1);
  expect(live()).toBe(1);
});

test('failed dials leave one timer, so a lost connection stays one', async () => {
  const count = () => dials.length;
  dials[dials.length - 1].socket!.end({ code: 1012, reason: '' });
  await settle();
  onAppState!('active');
  await settle();
  const after = count();
  await failAll();
  await new Promise((done) => setTimeout(done, 1100));
  expect(count()).toBe(after + 1);
  await answerAll();
  expect(live()).toBe(1);
});

test('the old connection ending says nothing about the new one', async () => {
  const old = dials[dials.length - 1].socket!;
  const previous = dials.length;
  const paired = hub.pair(LINK);
  await settle();
  const confirmed = answer(previous);
  await paired;
  old.end({ code: 1012, reason: '' });
  await settle();
  expect(hub.getMachine('m1')?.status).toBe('online');
  expect(hub.remote('m1')).toBe(confirmed as any);
  expect(dials).toHaveLength(previous + 1);
  expect(live()).toBe(1);
});

// Pairing again against that one connection: a replaced connection ends without taking its
// successor down, and a dial for the old link is dropped.
const answer = (at: number) => {
  const d = dials[at];
  d.socket = new Fake();
  d.resolve(d.socket);
  return d.socket;
};
const linkFor = (machine: string, device = 'phone') => ({ ...LINK, machine, name: machine, device });
test('removing a computer discards its earlier pairing handshake', async () => {
  const machine = 'remove-pending';
  await paired(linkFor(machine, 'saved'));
  const next = dials.length;
  const replacement = hub.pair(linkFor(machine, 'pending'));

  await hub.forget(machine);
  const probe = answer(next);
  await settle();
  await answerAll();

  expect(await replacement).toBe(false);
  expect(probe.closed).toBe(true);
  expect(hub.getMachine(machine)).toBeUndefined();
  expect(saved.filter((link) => link.machine === machine).map((link) => link.device)).toEqual(['saved']);
});

/** Answers once; the confirmed connection becomes the active connection. */
async function paired(link: any) {
  const from = dials.length;
  const done = hub.pair(link);
  await settle();
  const socket = answer(from);
  await done;
  await settle();
  return socket;
}

test('tapping retry while it dials does not dial again', async () => {
  const socket = await paired(linkFor('m4'));
  socket.end({ code: 4401, reason: '' });
  await settle();
  const before = dials.length;
  hub.reconnect('m4');
  hub.reconnect('m4');
  hub.reconnect('m4');
  expect(dials.length).toBe(before + 1);
  answer(before);
  await settle();
  expect(hub.getMachine('m4')?.status).toBe('online');
});

test('the old connection ending after a new pairing leaves the new one', async () => {
  const old = await paired(linkFor('m2'));
  const fresh = await paired(linkFor('m2'));
  expect(old.closed).toBe(true);
  old.end({ code: 1000, reason: '' });
  await settle();
  expect(hub.remote('m2')).toBe(fresh as any);
  expect(hub.getMachine('m2')?.status).toBe('online');
});

test('a pairing lost after confirmation does not reuse another device heartbeat', async () => {
  const machine = 'heartbeat-pairing';
  const now = Date.now;
  const pairThenFail = async (device: string) => {
    const from = dials.length;
    const save = savePair;
    try {
      savePair = async (value) => {
        dials[from].socket?.end({ code: 1012, reason: 'machine left' });
        await save(value);
      };
      const done = hub.pair(linkFor(machine, device));
      await settle();
      answer(from);
      expect(await done).toBe(true);
      expect(hub.getMachine(machine)?.link.device).toBe(device);
      expect(hub.getMachine(machine)?.status).toBe('offline');
      return hub.getMachine(machine)?.seen;
    } finally {
      savePair = save;
    }
  };
  try {
    Date.now = () => 100_000;
    await paired(linkFor(machine, 'first-device'));
    expect(hub.getMachine(machine)?.seen).toBe(100);
    Date.now = () => 200_000;
    expect(await pairThenFail('first-device')).toBe(100);
    expect(await pairThenFail('replacement-device')).toBeUndefined();
  } finally {
    Date.now = now;
    await hub.forget(machine);
  }
});

test('pairing again mid-dial drops that dial and dials the new link', async () => {
  const socket = await paired(linkFor('m3'));
  socket.end({ code: 4401, reason: '' });
  await settle();
  const pending = dials.length;
  hub.reconnect('m3');
  const again = linkFor('m3', 'phone-2');
  const done = hub.pair(again);
  await settle();
  const now = answer(pending + 1);
  await done;
  // The old dial answers late: nobody wants it. The confirmed new link stays in use.
  const late = answer(pending);
  await settle();
  expect(late.closed).toBe(true);
  expect(dials.at(-1)?.link).toBe(again);
  expect(dials).toHaveLength(pending + 2);
  await settle();
  expect(hub.remote('m3')).toBe(now as any);
  expect(hub.getMachine('m3')?.status).toBe('online');
});


test('an earlier pairing handshake cannot overwrite a newer confirmed device', async () => {
  const id = 'pair-order';
  const previous = dials.length;
  const first = hub.pair(linkFor(id, 'old-device'));
  const secondLink = linkFor(id, 'new-device');
  const second = hub.pair(secondLink);
  const current = answer(previous + 1);
  expect(await second).toBe(true);
  const superseded = answer(previous);
  expect(await first).toBe(false);
  expect(superseded.closed).toBe(true);
  expect(saved.filter(link => link.machine === id)).toEqual([secondLink]);
  expect(hub.remote(id)).toBe(current as any);
  expect(hub.getMachine(id)?.link.device).toBe('new-device');
  await hub.forget(id);
});

test('failed unpairing keeps the usable connection and a successful retry removes it', async () => {
  const socket = await paired(linkFor('forget-fails'));
  forgetFailure = true;
  try {
    await expect(hub.forget('forget-fails')).rejects.toThrow('Keychain delete failed');
    expect(socket.closed).toBe(false);
    expect(hub.remote('forget-fails')).toBe(socket as any);
    expect(hub.getMachine('forget-fails')?.status).toBe('online');
  } finally {
    forgetFailure = false;
  }
  await hub.forget('forget-fails');
  expect(socket.closed).toBe(true);
  expect(hub.remote('forget-fails')).toBeNull();
  expect(hub.getMachine('forget-fails')).toBeUndefined();
});

test('a quiet machine refreshes cards on the existing heartbeat', async () => {
  const original = globalThis.setInterval;
  let heartbeat: (() => void) | undefined;
  globalThis.setInterval = ((fn: () => void, ms: number) => {
    if (ms === 15_000) heartbeat = fn;
    return original(fn, ms);
  }) as typeof setInterval;
  try {
    for (const d of dials) d.socket?.close();
    hub.reconnect('m1');
    await answerAll();
    const socket = dials.at(-1)!.socket!;
    const before = socket.lists;
    expect(heartbeat).toBeDefined();
    heartbeat!();
    await settle();
    expect(socket.lists).toBe(before + 1);
  } finally {
    globalThis.setInterval = original;
  }
});

test('an old computer shows update guidance and receives no list or queued input', async () => {
  protocolVersion = 1;
  try {
    for (const d of dials) d.socket?.close();
    hub.reconnect('m1');
    await answerAll();
    const socket = dials.at(-1)!.socket!;
    expect(hub.getMachine('m1')?.status).toBe('refused');
    expect(hub.getMachine('m1')?.error).toMatch(/更新|Update/);
    expect(socket.lists).toBe(0);
    expect(socket.closed).toBe(true);
  } finally {
    protocolVersion = 2;
  }
});
for (const supported of [true, false]) {
  test(`a lost approval reply is retried only on a scoped host (${supported})`, async () => {
    async function connect(ops: string[]) {
      helloOps = ops;
      // A queued dial can outlive the socket installed by the hub.
      const previous = hub.remote('m1');
      previous?.close();
      hub.reconnect('m1');
      await answerAll();
      expect(hub.getMachine('m1')?.status).toBe('online');
      const current = hub.remote('m1');
      expect(current).toBeInstanceOf(Fake);
      expect(current).not.toBe(previous);
      return current as unknown as Fake;
    }
    try {
      const first = await connect(['answer', 'approvalscope']);
      first.dropApprovalReply = true;
      const payload = { terminal: 'fixture', session: 'conversation', turn: 'round', question: 'Confirm?', allow: false };
      const response = hub.write('m1', 'answer', payload, { capability: 'approvalscope' }).then(
        () => null,
        (error) => String((error as Error).message),
      );
      expect(first.approvals).toEqual([{ ...payload, request: expect.any(String) }]);
      const next = await connect(supported ? ['answer', 'approvalscope'] : ['answer']);
      const error = await response;
      if (supported) {
        expect(error).toBeNull();
        expect(next.approvals).toEqual(first.approvals);
      } else {
        expect(error).toMatch(/更新|Update/i);
        expect(next.approvals).toEqual([]);
      }
    } finally {
      helloOps = ['send'];
    }
  });
}
test('an older host can open an ordinary session but never receives a worktree open', async () => {
  try {
    helloOps = ['open'];
    hub.remote('m1')?.close();
    hub.reconnect('m1');
    await answerAll();
    const link = hub.remote('m1') as unknown as Fake;
    expect(link).toBeInstanceOf(Fake);
    const sent: Record<string, unknown>[] = [];
    const request = link.request.bind(link);
    link.request = (op, fields) => {
      if (op === 'open' && fields) sent.push(fields);
      return request(op, fields);
    };
    const session = { space: 'fixture', cwd: '/code/fixture', agent: 'claude' };
    const refusal = await hub.write('m1', 'open', { ...session, worktree: true }, { capability: 'openworktree' })
      .catch((error: unknown) => error);
    expect(refusal).toBeInstanceOf(UnknownWrite);
    expect(refusal).toHaveProperty('message', expect.stringMatching(/更新|Update/i));
    expect(sent).toEqual([]);
    await hub.write('m1', 'open', session);
    expect(sent).toEqual([{ ...session, request: expect.any(String) }]);
  } finally {
    helloOps = ['send'];
  }
});
test('a worktree open with a lost receipt is never replayed using a replacement pairing', async () => {
  const machine = 'worktree-pairing';
  const fields = { space: 'fixture', cwd: '/code/fixture', agent: 'claude', worktree: true, request: 'worktree-on-original-device' };
  const receipt = Promise.withResolvers<never>();
  try {
    helloOps = ['open', 'openworktree'];
    const first = await paired(linkFor(machine, 'original'));
    const sent: Record<string, unknown>[] = [];
    const firstRequest = first.request.bind(first);
    first.request = (op, data) => {
      if (op !== 'open' || !data) return firstRequest(op, data);
      sent.push(data);
      return receipt.promise;
    };
    const result = hub.write(machine, 'open', fields, { device: 'original', capability: 'openworktree' })
      .catch((error: unknown) => error);
    expect(sent).toEqual([fields]);

    const replacement = await paired(linkFor(machine, 'replacement'));
    const replayed: Record<string, unknown>[] = [];
    const replacementRequest = replacement.request.bind(replacement);
    replacement.request = (op, data) => {
      if (op === 'open' && data) replayed.push(data);
      return replacementRequest(op, data);
    };
    expect(first.closed).toBe(true);
    expect(hub.getMachine(machine)?.link.device).toBe('replacement');
    receipt.reject(new Error('original socket closed before its receipt arrived'));
    expect(await result).toBeInstanceOf(UnknownWrite);
    expect(replayed).toEqual([]);
  } finally {
    helloOps = ['send'];
    await hub.forget(machine);
  }
});
test('an identical refresh preserves the machine reference for subscribers', async () => {
  const before = hub.getMachine('m1');
  await hub.refresh('m1');
  await hub.refresh('m1');
  expect(hub.getMachine('m1')).toBe(before);
});


test('a heartbeat updates latency without replacing the machine used by every page', async () => {
  const before = hub.getMachine('m1');
  await new Promise(done => setTimeout(done, 15_100));
  expect(hub.getMachine('m1')).toBe(before);
  expect(hub.getMachine('m1')?.status).toBe('online');
}, 20_000);

test('the relays hello names are kept with the pairing for the next dial', async () => {
  helloRelays = ['ws://x', 'ws://y'];
  saved.length = 0;
  dials[dials.length - 1].socket!.end({ code: 1012, reason: '' });
  hub.reconnect('m1');
  await answerAll();
  expect(hub.getMachine('m1')?.link.alts).toEqual(['ws://y']);
  expect(saved.map((l) => l.alts)).toEqual([['ws://y']]);
  // The next dial is handed both. Its equal list is still checked by the store.
  dials[dials.length - 1].socket!.end({ code: 1012, reason: '' });
  hub.reconnect('m1');
  expect(dials[dials.length - 1].link.alts).toEqual(['ws://y']);
  await answerAll();
  expect(saved.map((l) => l.alts)).toEqual([['ws://y'], ['ws://y']]);
  helloRelays = undefined;
});

test('migration is confirmed only after saving for the current pairing and connection', async () => {
  const storage = persistRelays;
  const awaitingSave = Promise.withResolvers<boolean>();
  let wrote: any;
  helloRelays = [LINK.relay, 'ws://new.test'];
  helloMigration = 'current-routes';
  const redial = async () => {
    dials.at(-1)!.socket!.end({ code: 1012, reason: '' });
    await settle();
    hub.reconnect('m1');
    await answerAll();
    return dials.at(-1)!.socket!;
  };
  try {
    const previous = hub.getMachine('m1')!.link.alts;
    persistRelays = async (link) => {
      wrote = link;
      return awaitingSave.promise;
    };
    const duringWrite = await redial();
    expect(wrote.alts).toEqual(['ws://new.test']);
    expect(duringWrite.learned).toEqual([]);
    expect(hub.getMachine('m1')!.link.alts).toEqual(previous);
    awaitingSave.reject(new Error('could not save routing information'));
    await settle();
    expect(duringWrite.learned).toEqual([]);
    expect(hub.getMachine('m1')!.link.alts).toEqual(previous);

    persistRelays = async () => false;
    const stalePairing = await redial();
    expect(stalePairing.learned).toEqual([]);

    persistRelays = storage;
    const current = await redial();
    expect(current.learned).toEqual(['current-routes']);
    expect(hub.getMachine('m1')!.link.alts).toEqual(['ws://new.test']);
  } finally {
    helloRelays = undefined;
    helloMigration = undefined;
    persistRelays = storage;
  }
});

test('a connection waits for its live cards and labels a failed refresh as syncing', async () => {
  const previous = dials.at(-1)!.socket!;
  previous.end({ code: 1012, reason: '' });
  await settle();
  hub.reconnect('m1');
  const pending = dials.at(-1)!;
  let sendCount = 0;
  let rejectList = false;
  const firstList = Promise.withResolvers<any>();
  pending.socket = new class extends Fake {
    override async request(op: string) {
      if (op === 'send') sendCount++;
      if (op === 'list') {
        if (rejectList) throw new Error('list failed while connected');
        return firstList.promise;
      }
      return super.request(op);
    }
  }();
  pending.resolve(pending.socket);
  await settle();
  expect(hub.getMachine('m1')?.status).toBe('syncing');
  expect(hub.supports(hub.getMachine('m1'), 'send')).toBe(false);
  const sent = hub.write('m1', 'send', { text: 'when fresh' });
  await settle();
  expect(sendCount).toBe(0);
  firstList.resolve({ terminals: [{ id: 'fresh' }], spaces: [] });
  await sent;
  expect(sendCount).toBe(1);
  expect(hub.getMachine('m1')?.status).toBe('online');
  expect(hub.getMachine('m1')?.cards.at(0)?.id).toBe('fresh');

  rejectList = true;
  await hub.refresh('m1');
  expect(hub.getMachine('m1')?.status).toBe('syncing');
  expect(hub.getMachine('m1')?.error).toBeTruthy();
  expect(hub.getMachine('m1')?.cards.at(0)?.id).toBe('fresh');
  rejectList = false;
  await hub.refresh('m1');
  expect(hub.getMachine('m1')?.status).toBe('online');
  expect(hub.getMachine('m1')?.error).toBeUndefined();
});

test('failure to save the confirmed pairing keeps the old connection and closes the candidate', async () => {
  const id = 'pair-storage-failure';
  const original = await paired(linkFor(id, 'current'));
  const save = savePair;
  try {
    savePair = async () => { throw new Error('Pairing storage failed'); };
    const next = dials.length;
    const attempt = hub.pair(linkFor(id, 'attempted'));
    const candidate = answer(next);
    await expect(attempt).rejects.toThrow('Pairing storage failed');
    expect(candidate.closed).toBe(true);
    expect(original.closed).toBe(false);
    expect(hub.remote(id)).toBe(original as any);
    expect(hub.getMachine(id)?.link.device).toBe('current');
  } finally {
    savePair = save;
    await hub.forget(id);
  }
});

function captureHeartbeat() {
  const original = globalThis.setInterval;
  let last: (() => void) | undefined;
  globalThis.setInterval = ((fn: () => void, ms: number) => {
    if (ms === 15_000) last = fn;
    return original(fn, ms);
  }) as typeof setInterval;
  return { callback: () => last!, restore: () => { globalThis.setInterval = original; } };
}

test('a live migration retries only the failed stage and stops after one success', async () => {
  const beat = captureHeartbeat();
  const id = 'relay-retry';
  const storage = persistRelays;
  const save = Promise.withResolvers<boolean>();
  const receipt = Promise.withResolvers<void>();
  let saves = 0;
  helloRelays = [LINK.relay, 'ws://replacement.test'];
  helloMigration = 'current-move';
  persistRelays = async () => {
    if (++saves === 1) throw new Error('temporarily cannot store the new route');
    return save.promise;
  };
  try {
    const next = dials.length;
    const pairing = hub.pair(linkFor(id));
    const socket = answer(next);
    socket.learn = async () => {
      if (socket.learned.length === 1) throw new Error('host could not write the receipt');
      return receipt.promise;
    };
    await pairing;
    expect(saves).toBe(1);
    expect(socket.learned).toEqual([]);

    const pulse = beat.callback();
    pulse();
    pulse();
    await settle();
    expect(saves).toBe(2);
    expect(socket.learned).toEqual([]);
    save.resolve(true);
    await settle();
    expect(socket.learned).toEqual(['current-move']);
    expect(hub.getMachine(id)?.link.alts).toEqual(['ws://replacement.test']);

    pulse();
    pulse();
    await settle();
    expect(socket.learned).toEqual(['current-move', 'current-move']);
    expect(saves).toBe(2);
    receipt.resolve();
    await settle();
    pulse();
    await settle();
    expect(socket.learned).toHaveLength(2);
    expect(hub.remote(id)).toBe(socket as any);
    expect(hub.getMachine(id)?.status).toBe('online');
    expect(dials).toHaveLength(next + 1);
  } finally {
    beat.restore();
    helloRelays = helloMigration = undefined;
    persistRelays = storage;
    await hub.forget(id);
  }
});

for (const replace of [false, true]) {
  test(`a late saved route cannot confirm on an old connection after ${replace ? 're-pairing' : 'a new migration'}`, async () => {
    const beat = captureHeartbeat();
    const id = 'relay-moving';
    const storage = persistRelays;
    const oldSave = Promise.withResolvers<boolean>();
    const firstRoute = ['ws://first-route.test'];
    const secondRoute = ['ws://second-route.test'];
    helloRelays = [LINK.relay, ...firstRoute];
    helloMigration = 'earlier';
    persistRelays = async (value) => value.alts[0] === firstRoute[0] ? oldSave.promise : true;
    try {
      const old = await paired(linkFor(id, 'original'));
      const oldPulse = beat.callback();
      expect(old.learned).toEqual([]);
      helloRelays = [LINK.relay, ...secondRoute];
      helloMigration = 'current';
      let current: Fake;
      if (replace) {
        current = await paired(linkFor(id, 'replacement'));
      } else {
        old.end({ code: 1012, reason: 'relay settings changed' });
        hub.reconnect(id);
        current = answer(dials.length - 1);
        await settle();
      }
      oldSave.resolve(true);
      oldPulse();
      beat.callback()();
      await settle();
      expect(old.learned).toEqual([]);
      expect(current.learned).toEqual(['current']);
      expect(hub.getMachine(id)?.link.alts).toEqual(secondRoute);
      expect(hub.getMachine(id)?.link.device).toBe(replace ? 'replacement' : 'original');
    } finally {
      beat.restore();
      helloRelays = helloMigration = undefined;
      persistRelays = storage;
      await hub.forget(id);
    }
  });
}

test('re-pairing waits for the original opt-out decision and a stale removal cannot forget a replacement', async () => {
  // Saving before the opt-out callback, ignoring cancellation or trusting the machine ID
  // instead of the confirmed pairing would change the link trace.
  const id = 'push-detach';
  const first = linkFor(id, 'first');
  const next = linkFor(id, 'next');
  const old = await paired(first);
  const previous = hub.getMachine(id)!;
  const decision = Promise.withResolvers<boolean>();
  const started = Promise.withResolvers<void>();
  const checks: unknown[] = [];
  const verify = async (m: typeof previous) => {
    checks.push(m.link);
    started.resolve();
    return decision.promise;
  };
  const candidate = hub.pair(next, verify);
  const newSocket = answer(dials.length - 1);
  await started.promise;
  const savedWhilePending = saved.filter(l => l.machine === id);
  const oldWhilePending = old.closed;
  decision.resolve(false);
  const cancelled = await candidate;
  const savedAfterCancel = saved.filter(l => l.machine === id);
  const accepted = hub.pair(next, async m => { checks.push(m.link); return true; });
  answer(dials.length - 1);
  const confirmed = await accepted;
  const stale = await hub.forget(id, previous).then(() => 'deleted', e => e.message);
  expect({ checks, savedWhilePending, oldWhilePending, cancelled, closed: newSocket.closed,
    savedAfterCancel, confirmed, stale, saved: saved.filter(l => l.machine === id), current: hub.getMachine(id)?.link })
    .toEqual({ checks: [first, first], savedWhilePending: [first], oldWhilePending: false,
      cancelled: false, closed: true, savedAfterCancel: [first], confirmed: true,
      stale: '未能移除这台电脑，请重试', saved: [first, next], current: next });
  await hub.forget(id);
});
