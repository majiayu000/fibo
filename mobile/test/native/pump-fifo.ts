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
const leaveChat: (() => void)[] = [];
let refIndex = 0;
mock.module('react', () => ({
  ...React,
  useEffect: (run: () => void) => run(),
  useLayoutEffect: (run: () => void | (() => void)) => {
    const cleanup = run();
    if (cleanup) leaveChat.push(cleanup);
  },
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
mock.module('../../src/actions', () => ({ confirm: async () => false, oops: () => undefined }));

const machine = { id: 'host-1', status: 'online', link: { device: 'dev-1' }, cards: [] as Partial<Card>[], ops: ['send'] };
const calls: { terminal: string; text: string; session: unknown; hasSession: boolean; request: unknown; how: unknown; draft: unknown; draftInstance: unknown; images: unknown; resolve: (reply?: unknown) => void; reject: (e: Error) => void }[] = [];
mock.module('../../src/remote/hub', () => ({
  getMachine: () => machine,
  useHub: () => ({ loaded: true, machines: [machine] }),
  supports: (m: typeof machine, op: string) => m.ops.includes(op),
  write(_machine: string, op: string, fields: Record<string, unknown>) {
    return new Promise<unknown>((resolve, reject) => {
      calls.push({
        terminal: String(fields.terminal),
        text: op === 'image' ? '[upload]' : String(fields.text),
        session: fields.session,
        hasSession: 'session' in fields,
        request: fields.request,
        how: fields.how,
        draft: fields.draft,
        draftInstance: fields.draft_instance,
        images: fields.images,
        resolve,
        reject,
      });
    });
  },
}));

try {
  const outbox = await import('../../src/store/outbox');
  const { Pump } = await import('../../src/remote/pump');
  const { Refused } = await import('../../src/remote/client');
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

  // While the Agent works a queued message waits for the turn, on a CLI known to queue; its
  // resend goes the same way after the turn, since the computer checks the id's request.
  const refused = async (why: string) => {
    calls.at(-1)!.reject(new Refused(why));
    await Bun.sleep(10);
  };
  const controls = { steer: true } as Card['controls'];
  machine.ops = ['send', 'steer'];
  machine.cards = [{ id: 't1', phase: 'working', controls }, { id: 't2', phase: 'working' }];
  const working = await outbox.enqueue({ ...item, text: 'after this turn' });
  await outbox.enqueue({ ...item, terminal: 't2', text: 'no known queue key' });
  await renderPump();
  assert.deepEqual(calls.slice(6).map(c => [c.request === working.id, c.how]), [[true, 'queue'], [false, undefined]]);
  calls[7].resolve();
  calls[6].reject(new Error('connection lost'));
  await Bun.sleep(10);
  machine.cards = [{ id: 't1', phase: 'idle', controls }];
  await outbox.retry(working.id);
  await renderPump();
  assert.deepEqual([calls[8].request, calls[8].how], [working.id, 'queue']);

  // The same refusal twice may be the kept answer to a used-up id. The next try gets a new one,
  // but a lost connection never does: there the old id is what prevents a duplicate.
  await refused('first answer');
  assert.ok(!outbox.unsent()[0].spent);
  await outbox.retry(working.id);
  await renderPump();
  assert.equal(calls[9].request, working.id);
  await refused('first answer');
  assert.equal(outbox.unsent()[0].spent, true);
  await outbox.retry(working.id);
  await renderPump();
  assert.notEqual(calls[10].request, working.id);
  assert.equal(calls[10].text, 'after this turn');
  for (const n of [11, 12]) {
    calls[n - 1].reject(new Error('unsure'));
    await Bun.sleep(10);
    assert.ok(!outbox.unsent()[0].spent);
    await outbox.retry(outbox.unsent()[0].id);
    await renderPump();
    assert.equal(calls[n].request, calls[10].request);
  }
  calls[12].reject(new Error('unsure'));
  await Bun.sleep(10);

  // The computer forgets an id after a day: past that a resend could run twice, so it asks.
  const realNow = Date.now;
  const day = 24 * 60 * 60 * 1000;
  Date.now = () => realNow() + day;
  await outbox.retry(outbox.unsent()[0].id);
  await renderPump();
  assert.equal(calls.length, 13, 'not sent by itself');
  assert.equal(outbox.unsent()[0].spent, true);
  await outbox.drop(outbox.unsent()[0].id);

  // Never tried, however long it waited: nothing to duplicate.
  const old = await outbox.enqueue({ ...item, text: 'waited two days' });
  Date.now = () => realNow() + 3 * day;
  await renderPump();
  assert.equal(calls[13].request, old.id);
  calls[13].resolve();
  await Bun.sleep(10);
  Date.now = realNow;

  // Words in the computer's input box hold a message back: nothing was typed, so it stays, with
  // those words, and blocks its lane until the person tries again or chooses to send both.
  assert.ok(calls.every((c) => c.draft === undefined), 'a computer that cannot tell is not asked');
  const { sendOrKeep, sendToConversation } = await import('../../src/remote/sendMessage');
  machine.ops = ['send', 'steer', 'senddraft'];
  machine.cards = [{ id: 't1', phase: 'working', controls }];
  machine.status = 'offline';
  const over = await outbox.enqueue({ ...item, text: 'over a draft', images: ['/kept/a.png'], steer: true });
  await outbox.enqueue({ ...item, text: 'behind it' });
  await outbox.enqueue({ ...item, text: 'third' });
  await renderPump();
  assert.equal(calls.length, 14);
  await outbox.reloadOutbox();
  machine.status = 'online';
  await renderPump();
  await renderPump();
  assert.equal(calls.length, 15, 'another render while awaiting the receipt must not resend');
  assert.deepEqual([calls[14].draft, calls[14].how, calls[14].images], ['ask', 'steer', ['/kept/a.png']]);
  calls[14].resolve({ draft: 'half a sentence', draft_instance: 'first' });
  await Bun.sleep(10);
  await renderPump();
  assert.equal(calls.length, 15);
  assert.equal(outbox.unsent()[0].held, 'half a sentence');
  assert.ok(outbox.unsent()[0].error);
  // The computer is online now. A new send from the page must still wait its turn.
  const fourth = sendOrKeep(machine as never, { ...item, text: 'fourth', images: ['/kept/c.png'] }, 'steer');
  assert.equal(calls.length, 15, 'a live send must not overtake the held head');
  assert.equal(await fourth, 'queued');
  await outbox.reloadOutbox();
  assert.deepEqual(outbox.unsent().map(u => u.text), ['over a draft', 'behind it', 'third', 'fourth']);
  // Held twice says nothing about its id, unlike the same refusal twice.
  await outbox.retry(over.id);
  await renderPump();
  assert.deepEqual([calls[15].request, calls[15].draft], [over.id, 'ask']);
  calls[15].resolve({ draft: 'half a sentence', draft_instance: 'first' });
  await Bun.sleep(10);
  assert.ok(!outbox.unsent()[0].spent);
  assert.equal(calls[15].draftInstance, undefined, 'retry is not consent');
  await outbox.join(over.id, 'first');
  await outbox.reloadOutbox();
  await renderPump();
  assert.deepEqual([calls[16].request, calls[16].draft, calls[16].draftInstance], [over.id, 'ask', 'first']);
  // The computer was edited while the first preview was visible. Even an identical
  // redacted preview must be confirmed again, and a stale button cannot approve it.
  calls[16].resolve({ draft: 'half a sentence', draft_instance: 'changed' });
  await Bun.sleep(10);
  await outbox.join(over.id, 'first');
  await renderPump();
  assert.equal(calls.length, 17);
  assert.equal(outbox.unsent()[0].held, 'half a sentence');
  await outbox.join(over.id, 'changed');
  await renderPump();
  assert.deepEqual([calls[17].request, calls[17].draft, calls[17].draftInstance], [over.id, 'ask', 'changed']);
  calls[17].resolve({});
  await Bun.sleep(10);
  for (const text of ['behind it', 'third', 'fourth']) {
    await renderPump();
    const next = calls.at(-1)!;
    assert.equal(next.draftInstance, undefined);
    assert.deepEqual([next.session, next.text, next.draft], [item.session, text, 'ask'], 'the choice was for that one message');
    next.resolve({});
    await Bun.sleep(10);
  }
  assert.deepEqual([calls[20].how, calls[20].images], ['steer', ['/kept/c.png']]);
  assert.deepEqual(outbox.unsent(), []);

  // Sent from a page: held, it is kept as such a row; else nothing is kept.
  const page = async (reply: unknown) => {
    const sent = sendOrKeep(machine as never, { ...item, text: 'from a page', images: ['/kept/b.png'] }, 'steer');
    calls.at(-1)!.resolve(reply);
    return sent;
  };
  assert.equal(await page({}), undefined);
  assert.deepEqual(outbox.unsent(), []);
  assert.equal(await page({ draft: 'typed there', draft_instance: 'on-page' }), 'held');
  assert.equal(outbox.unsent()[0].draftInstance, 'on-page');
  const { held: words, text, images, steer, error, tried } = outbox.unsent()[0];
  assert.deepEqual([words, text, images, steer, !!error, tried], ['typed there', 'from a page', ['/kept/b.png'], true, true, 0]);
  const otherChat = sendOrKeep(machine as never, { ...item, terminal: 't2', session: 's2', text: 'elsewhere' });
  const live = calls.at(-1)!;
  assert.deepEqual([live.terminal, live.session, live.text], ['t2', 's2', 'elsewhere']);
  live.resolve({});
  assert.equal(await otherChat, undefined);
  assert.deepEqual(outbox.unsent().map(u => u.session), ['s1']);
  await outbox.drop(outbox.unsent()[0].id);

  // Start a picture in chat, reopen that chat and send again, then send feedback from Diff.
  // A different conversation must not wait for any of them.
  const same = { id: item.terminal, session: item.session };
  const otherPane = { id: 't2', session: 's2' };
  machine.cards = [same, otherPane];
  const photo = { ...item, text: 'A', pictures: [{ uri: 'a.jpg', base64: 'AA==' }] };
  const from = calls.length;
  const a = sendOrKeep(machine as never, photo, 'queue');
  const b = sendOrKeep(machine as never, { ...item, text: 'B' });
  const d = sendToConversation(machine.id, same, 'D');
  const c = sendToConversation(machine.id, otherPane, 'C');
  const order = () => calls.slice(from).map(call => call.text);
  assert.deepEqual(order(), ['[upload]', 'C'], 'only the upload and the other chat may start');
  calls[from + 1].resolve();
  await c;
  calls[from].resolve({ path: '/kept/a.jpg' });
  await Bun.sleep(0);
  assert.deepEqual(order(), ['[upload]', 'C', ' A']);
  assert.deepEqual(calls.at(-1)!.images, ['/kept/a.jpg']);
  calls.at(-1)!.resolve();
  await a;
  await Bun.sleep(0);
  assert.equal(calls.at(-1)!.text, 'B');
  calls.at(-1)!.resolve();
  await b;
  await Bun.sleep(0);
  assert.equal(calls.at(-1)!.text, 'D');
  calls.at(-1)!.resolve();
  await d;
  assert.deepEqual(order(), ['[upload]', 'C', ' A', 'B', 'D']);

  const { chatDraft, keepChatDraft, sendDraft } = await import('../../src/store/chatDraft');
  const { tr } = await import('../../src/i18n');

  // Once the photo has reached the terminal, even a failed send may leave the
  // attachment there. Neither a waiting chat nor Diff may press Enter or replay.
  for (const status of ['online', 'offline']) {
    const first: number = calls.length;
    const target = { ...item, session: 'recovery-' + status };
    const update = keepChatDraft.bind(null, target);
    const attempt = (draft: { text: string; pictures: typeof photo.pictures }) => {
      update(() => draft);
      return sendDraft(update, draft, async () => {
        await sendOrKeep(machine as never, { ...item, ...draft });
        return true;
      });
    };
    const results = Promise.allSettled([
      attempt({ text: 'A', pictures: photo.pictures }),
      attempt({ text: 'B', pictures: [] }),
      sendToConversation(machine.id, same, 'D'),
    ]);
    calls.at(-1)!.resolve({ path: '/kept/a.jpg' });
    await Bun.sleep(0);
    assert.equal(calls.at(-1)!.text, ' A');
    machine.status = status;
    calls.at(-1)!.reject(new Error('receipt lost'));
    await Bun.sleep(0);
    assert.deepEqual(calls.slice(first).map(c => c.text), ['[upload]', ' A']);
    const answers = await results;
    const warning = tr('上一条发送结果未确认，这条未发送。请先核对电脑上的对话和输入框，再决定是否重发。');
    assert.deepEqual(answers.map(r => r.status === 'rejected' && r.reason.message), ['receipt lost', warning, warning]);
    const draft = chatDraft(target);
    assert.deepEqual([draft, ...(draft.saved ?? [])].map(d => [d.text, d.pictures.length]), [['A', 1], ['B', 0]]);
    await outbox.reloadOutbox();
    assert.deepEqual(outbox.unsent(), []);
    machine.status = 'online';
    await renderPump();
    assert.equal(calls.length, first + 2);
    const retry = sendToConversation(machine.id, same, 'checked');
    assert.equal(calls.at(-1)!.text, 'checked');
    calls.at(-1)!.resolve();
    await retry;
  }

  // Reopen the chat offline while A is uploading. Before A finishes the second
  // message must be back in its draft, not hidden in a promise or accepted for replay.
  const keep = (edit: Parameters<typeof keepChatDraft>[1]) => keepChatDraft(item, edit);
  const message = { text: 'offline', pictures: [] };
  const original = { text: photo.text, pictures: photo.pictures };
  keep(() => original);
  const failed = sendDraft(keep, original, async () => {
    await sendOrKeep(machine as never, photo);
    return true;
  });
  machine.status = 'offline';
  keep(() => message);
  const notice = tr('上一条还在发送，这条未排队。请稍后再发。');
  let why = '';
  const blocked = sendDraft(keep, message, async () => {
    try {
      await sendOrKeep(machine as never, { ...item, text: message.text });
      return true;
    } catch (e) {
      why = (e as Error).message;
      return false;
    }
  });
  await Bun.sleep(0);
  assert.equal(chatDraft(item).text, message.text, 'an offline tap must not disappear behind an upload');
  assert.equal(why, notice);
  await blocked;
  await assert.rejects(sendToConversation(machine.id, same, 'feedback'), { message: notice });
  await outbox.reloadOutbox();
  assert.deepEqual(outbox.unsent(), []);
  machine.status = 'online';
  const afterFailure = sendToConversation(machine.id, same, 'online feedback');
  await renderPump();
  assert.equal(calls.at(-1)!.text, '[upload]');
  calls.at(-1)!.reject(new Error('upload failed'));
  await assert.rejects(failed, /upload failed/);
  await Bun.sleep(0);
  assert.equal(calls.at(-1)!.text, 'online feedback');
  calls.at(-1)!.resolve();
  await afterFailure;
  assert.deepEqual(outbox.unsent(), []);
  assert.equal(chatDraft({ ...item }).text, message.text);
  assert.deepEqual(chatDraft(item).saved, [original], 'the upload recovers without replacing the offline draft');
  assert.equal(chatDraft({ ...item, device: 'replacement' }).text, '');

  // An explicit retry after A fails saves normally and survives reloading the outbox.
  machine.status = 'offline';
  await sendDraft(keep, message, async () =>
    (await sendOrKeep(machine as never, { ...item, text: message.text })) === 'queued');
  assert.equal(chatDraft(item).text, '');
  await outbox.reloadOutbox();
  assert.deepEqual(outbox.unsent().map(u => u.text), ['offline']);
  machine.status = 'online';

  // An older outbox head keeps its place, followed by the picture and feedback.
  const queuedPhoto = sendOrKeep(machine as never, photo);
  const queuedFeedback = sendToConversation(machine.id, same, 'behind photo');
  calls.at(-1)!.resolve({ path: '/kept/next.jpg' });
  assert.deepEqual(await Promise.all([queuedPhoto, queuedFeedback]), ['queued', 'queued']);
  assert.deepEqual(outbox.unsent().map(u => u.text), ['offline', ' A', 'behind photo']);
  assert.deepEqual(outbox.unsent()[1].images, ['/kept/next.jpg']);
  assert.ok(!('pictures' in outbox.unsent()[1]), 'only uploaded paths belong in the outbox');
  for (const row of outbox.unsent()) await outbox.drop(row.id);

  // A hold discovered after the next tap must still become the outbox head.
  const holding = sendOrKeep(machine as never, { ...item, text: 'held first' });
  const behind = sendToConversation(machine.id, same, 'next');
  calls.at(-1)!.resolve({ draft: 'unfinished', draft_instance: 'new' });
  assert.deepEqual(await Promise.all([holding, behind]), ['held', 'queued']);
  assert.deepEqual(outbox.unsent().map(u => u.text), ['held first', 'next']);
  for (const row of outbox.unsent()) await outbox.drop(row.id);

  // A queued page action still belongs to the pairing and conversation shown when tapped.
  for (const change of ['session', 'device']) {
    const first = sendOrKeep(machine as never, { ...item, text: 'first' });
    const next = sendToConversation(machine.id, same, 'stale');
    if (change === 'session') machine.cards = [{ ...same, session: 'replacement' }];
    else machine.link.device = 'new';
    calls.at(-1)!.resolve();
    await first;
    await assert.rejects(next);
    assert.equal(calls.at(-1)!.text, 'first');
    machine.cards = [same];
    machine.link.device = item.device;
  }

  // The new chat is already mounted when the old upload finishes. It must show
  // the failed draft without another visit, even with a newer message in its box.
  const { useWordsFollow } = await import('../../src/ui/useWordsFollow');
  for (const text of ['', 'B']) {
    const old = { ...item, session: `moved-${text}` };
    const next = { ...old, terminal: 't2' };
    const update = keepChatDraft.bind(null, old);
    machine.cards = [{ id: old.terminal, session: old.session }];
    useWordsFollow(old, true, false); // the earlier screen can still be in the navigation stack
    update(() => original);
    const uploading = sendDraft(update, original, async () => {
      await sendOrKeep(machine as never, { ...old, ...original });
      return true;
    });
    const picture = calls.at(-1)!;
    assert.equal(picture.text, '[upload]');
    machine.cards = [{ id: next.terminal, session: next.session }];
    const others = [{ ...next, device: 'other' }, { ...next, machine: 'elsewhere' }, { ...next, session: 'another' }];
    for (const other of others) useWordsFollow(other, true, true);
    useWordsFollow(next, true, true);
    if (text) {
      keepChatDraft(next, () => ({ text, pictures: [] }));
      assert.equal(chatDraft(next).text, text, 'a mounted older screen must not pull ordinary typing back');
    }
    picture.resolve({ path: '/kept/old.jpg' });
    await assert.rejects(uploading, { message: tr('这段对话已经不在这个终端里了') });
    assert.equal(calls.at(-1), picture, 'no message was sent to either terminal');
    assert.deepEqual(chatDraft(next), text ? { text, pictures: [], saved: [original] } : original);
    for (const other of [old, ...others]) assert.deepEqual(chatDraft(other), { text: '', pictures: [] });
    for (const leave of leaveChat.splice(0)) leave();
    useWordsFollow(next, false, true);
    update(() => original);
    assert.deepEqual(chatDraft(old), original, 'a closed or inactive chat cannot take another draft');
  }

  // T1 blurs but stays mounted. A failure in the focused T2 must leave both its
  // recovered message and the newer typing there, not hand either back to T1.
  const background = { ...item, session: 'two-visits' };
  const foreground = { ...background, terminal: 't2' };
  machine.cards = [background, foreground].map(({ terminal: id, session }) => ({ id, session }));
  useWordsFollow(background, true, true);
  for (const leave of leaveChat.splice(0)) leave();
  useWordsFollow(background, true, false);
  useWordsFollow(foreground, true, true);
  const activeEdit = keepChatDraft.bind(null, foreground);
  const bText = { text: 'B', pictures: [] };
  const cText = { text: 'C', pictures: [] };
  activeEdit(() => bText);
  const sendingB = sendDraft(activeEdit, bText, async () => {
    await sendOrKeep(machine as never, { ...foreground, ...bText });
    return true;
  });
  activeEdit(() => cText);
  calls.at(-1)!.reject(new Error('send failed'));
  await assert.rejects(sendingB, /send failed/);
  assert.deepEqual(chatDraft(foreground), { ...cText, saved: [bText] });
  assert.equal(chatDraft(background).text, '');
  for (const leave of leaveChat.splice(0)) leave();

  // A live move updates the durable outbox even off screen. The draft waits
  // for focus and is collected then, without another change to the live target.
  const offscreen = { ...item, session: 'refocus' };
  const resumed = { ...offscreen, terminal: 'resumed' };
  await outbox.enqueue({ ...offscreen, text: 'queued' });
  keepChatDraft(offscreen, () => cText);
  useWordsFollow(resumed, true, false);
  await outbox.reloadOutbox();
  assert.equal(outbox.unsent()[0].terminal, resumed.terminal);
  assert.equal(chatDraft(resumed).text, '');
  useWordsFollow(resumed, true, true);
  assert.deepEqual(chatDraft(resumed), cText);
  assert.equal(chatDraft(offscreen).text, '');
  for (const leave of leaveChat.splice(0)) leave();

  console.log(JSON.stringify({ ok: true }));
} finally {
  rmSync(documents, { recursive: true, force: true });
}
