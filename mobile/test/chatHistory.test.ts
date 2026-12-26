import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';

import { ChatPoll, mergeChat, readChatPage, type HistoryPage, type HistoryMessage } from '../src/remote/chatHistory';
import { closed, opened } from '../src/ui/opening';

const message = (seq: number, text: string): HistoryMessage => ({ seq, text, at: seq, role: 'agent' });
const page = (generation: string, messages: HistoryMessage[]): HistoryPage<HistoryMessage> =>
  ({ session: 's', generation, messages, more: false });

test('an append keeps older loaded pages and needs one request', async () => {
  let calls = 0;
  const result = await readChatPage(async () => { calls++; return page('a', [message(2, 'new')]); }, { after: 1 }, 'a');
  expect(calls).toBe(1);
  expect(mergeChat([message(1, 'old')], result.messages, result.reset).map(m => m.text)).toEqual(['old', 'new']);
});

test('stops take their places among the messages, and each comes once', async () => {
  const stop = (seq: number) => ({ seq, at: seq, label: '停下了', tools: { commands: seq } });
  const first = await readChatPage(async () => ({ ...page('a', [message(1, 'x'), message(5, 'y')]), stops: [stop(3), stop(7)] }), {}, null);
  expect(first.messages.map((m) => [m.seq, m.role])).toEqual([[1, 'agent'], [3, 'stop'], [5, 'agent'], [7, 'stop']]);
  expect(first.messages[3]).toMatchObject({ text: '停下了', tools: { commands: 7 } });
  // The next poll goes on from the stop, as from a message; one told again is not drawn twice.
  const again = await readChatPage(async () => ({ ...page('a', []), stops: [stop(7), stop(9)] }), { after: 7 }, 'a');
  expect(mergeChat(first.messages, again.messages, again.reset).map((m) => m.seq)).toEqual([1, 3, 5, 7, 9]);
  // A computer from before stops: the page as it came.
  const older = page('a', [message(1, 'x')]);
  expect((await readChatPage(async () => older, {}, null)).messages).toBe(older.messages);
});

for (const cursor of [{ after: 100 }, { before: 100 }]) {
  for (const replacement of [[message(1, 'corrected')], []]) {
    test(`rewrite clears old messages even when delta is empty: ${JSON.stringify(cursor)} / ${replacement.length}`, async () => {
      const calls: Record<string, unknown>[] = [];
      const result = await readChatPage(async fields => {
        calls.push(fields);
        return calls.length === 1 ? page('b', []) : page('b', replacement);
      }, { session: 's', ...cursor, tools: true }, 'a');
      expect(calls).toEqual([{ session: 's', ...cursor, tools: true }, { session: 's', limit: 50, tools: true }]);
      expect(result.reset).toBe(true);
      expect(mergeChat([message(100, 'withdrawn')], result.messages, result.reset)).toEqual(replacement);
    });
  }
}

test('reconnect already has the newest page, including another rewrite during reload', async () => {
  let calls = 0;
  const first = await readChatPage(async () => { calls++; return page('b', []); }, { terminal: 't' }, 'a');
  expect(first.reset).toBe(true);
  expect(calls).toBe(1);
  const again = await readChatPage(async () => page(++calls === 2 ? 'b' : 'c', []), { after: 10 }, 'a');
  expect(again.generation).toBe('c');
  expect(again.reset).toBe(true);
});

test('distinct same-second messages survive overlapping pages', () => {
  const a = { seq: 21, at: 100, role: 'user', text: 'Continue' };
  const b = { ...a, seq: 42 };
  expect(mergeChat([a], [a, b, b])).toEqual([a, b]);
  expect(mergeChat([b], [a, b])).toEqual([a, b]);
  expect(mergeChat([a], [a])).toEqual([a]);
});

function nativeCache() {
  const output = execFileSync(process.execPath, [new URL('./native/chat-cache.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  return JSON.parse(output);
}

test('an authoritative empty page removes the previously cached conversation', () => {
  expect(nativeCache().history).toEqual({ before: 'original', offline: 'original', cleared: null, newSession: 'replacement' });
});

test('offline chat belongs to the pairing that saved it', () => {
  expect(nativeCache().pairing).toEqual({
    legacy: null, beforeNewHistory: null, previousPairCleared: null,
    currentAfterClear: 'Confirmed history', currentHistory: 'Confirmed history',
    unpaired: null, unpairedWrote: false,
  });
});

test('each opening of the terminal sheet starts with a fresh snapshot', () => {
  const first = opened({ visible: false, id: 0 });
  expect(first).toEqual({ visible: true, id: 1 });
  expect(opened(first)).toBe(first);
  // Closing keeps the key for the animation; the next opening gets another.
  const shut = closed(first, 1);
  expect(shut).toEqual({ visible: false, id: 1 });
  const second = opened(shut);
  expect(second.id).toBe(2);
  expect(closed(second, 1)).toBe(second);
  const route = readFileSync(new URL('../src/app/chat.tsx', import.meta.url), 'utf8');
  expect(route.includes('onTerminal={term.open}')).toBe(true);
  expect(route).toMatch(/<TerminalSheet key=\{term\.id\} visible=\{term\.visible\}/);
});

test('the chat route remounts its read state when the selected machine is paired again', () => {
  const route = readFileSync(new URL('../src/app/chat.tsx', import.meta.url), 'utf8');
  expect(route.includes('const device = m?.link.device;')).toBe(true);
  expect(route.includes('key={JSON.stringify({ machine, terminal, device, session })}')).toBe(true);
  expect(route.includes('cachedChat<Message>(machine, shelf, device)')).toBe(true);
  expect(route.includes('getMachine(machine)?.link.device === device ? remote(machine) : null')).toBe(true);
});

test('only returning to the same loaded chat asks now, without waiting two seconds', () => {
  const poll = new ChatPoll();
  const reads: string[] = [];
  const read = async (session: string) => { reads.push(session); };
  poll.watch(true, null, read);
  poll.watch(true, 's', read)?.();
  poll.watch(false, 's', read);
  poll.watch(true, 'other', read)?.();
  poll.watch(false, 'other', read);
  poll.watch(true, null, read);
  poll.watch(true, 'other', read)?.();
  expect(reads).toEqual([]);
  poll.watch(false, 'other', read);
  const leave = poll.watch(true, 'other', read);
  expect(reads).toEqual(['other']);
  leave?.();
});

test('rapid returns discard the old answer and coalesce into one follow-up read', async () => {
  const poll = new ChatPoll();
  const first = Promise.withResolvers<void>();
  const received: number[] = [];
  let reads = 0;
  const read = async (_session: string, current: () => boolean) => {
    const n = ++reads;
    if (n === 1) await first.promise;
    if (current()) received.push(n);
  };
  const back = () => {
    poll.watch(false, 's', read);
    return poll.watch(true, 's', read);
  };
  back()?.();
  back()?.();
  const leave = back();
  expect(reads).toBe(1);
  first.resolve();
  await Bun.sleep(0);
  expect(reads).toBe(2);
  expect(received).toEqual([2]);
  leave?.();
});
