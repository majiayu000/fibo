// The copy buttons on a terminal's last lines and on a tool's output: the whole text as it
// is, and a note that says so and then goes away.
import { expect, mock, test } from 'bun:test';

let copied: string[] = [];
let finish: (ok: boolean) => void;
mock.module('expo-clipboard', () => ({
  setStringAsync: async (text: string) => {
    copied.push(text);
    if (text === 'pending') return new Promise<boolean>((resolve) => { finish = resolve; });
    if (text === 'clipboard unavailable') throw new Error('unavailable');
    return text !== 'clipboard denied';
  },
}));

const { createCopyNotice, NOTE_MS, tryCopy } = await import('../src/ui/copy');
const { textRows } = await import('../src/ui/toolview');

test('the text goes out as the terminal has it, not as the rows draw it', async () => {
  copied = [];
  const long = `$ ${'x'.repeat(2500)}\n  second line\n\n  fourth`;
  // Rows break a long line for drawing; the copy must not.
  expect(textRows(long).length).toBeGreaterThan(4);
  const notes: string[] = [];
  const button = createCopyNotice((n) => notes.push(n));
  const write = button.copy(long, '已复制');
  expect(copied).toEqual([long]);
  expect(notes).toEqual(['']);
  await write;
  expect(notes).toEqual(['', '已复制']);
  button.cancel();
});

test('a copy reports only an accepted write as successful', async () => {
  copied = [];
  const code = '  example\n\n  indented';
  expect(await tryCopy(code)).toBe(true);
  expect(await tryCopy('clipboard denied')).toBe(false);
  expect(await tryCopy('clipboard unavailable')).toBe(false);
  expect(copied).toEqual([code, 'clipboard denied', 'clipboard unavailable']);
});

test('terminal and tool copy show a retry on denied or rejected writes', async () => {
  for (const text of ['clipboard denied', 'clipboard unavailable']) {
    const notes: string[] = [];
    const button = createCopyNotice((n) => notes.push(n));
    await button.copy(text, '已复制全部');
    expect(notes).toEqual(['', '复制失败，重试']);
    await button.copy('again', '已复制全部');
    expect(notes.at(-1)).toBe('已复制全部');
    button.cancel();
  }
});

test('a late result cannot speak for a later tap or a closed sheet', async () => {
  const notes: string[] = [];
  const button = createCopyNotice((n) => notes.push(n));
  const old = button.copy('pending', '已复制全部');
  await button.copy('clipboard denied', '已复制');
  finish(true);
  await old;
  expect(notes).toEqual(['', '', '复制失败，重试']);
  const closing = button.copy('pending', '已复制');
  button.cancel();
  finish(false);
  await closing;
  expect(notes).toEqual(['', '', '复制失败，重试', '']);
});

test('a prior expiry cannot clear the current note, even when already queued', async () => {
  const timer = globalThis.setTimeout;
  const expiries: (() => void)[] = [];
  (globalThis as any).setTimeout = (f: () => void, ms: number) => {
    expect(ms).toBe(NOTE_MS);
    expiries.push(f);
  };
  try {
    const notes: string[] = [];
    const button = createCopyNotice((n) => notes.push(n));
    await button.copy('a', '已复制');
    await button.copy('b', '已复制全部');
    expiries[0]();
    expect(notes.at(-1)).toBe('已复制全部');
    expiries[1]();
    expect(notes.at(-1)).toBe('');
    await button.copy('c', '已复制');
    button.cancel();
    expiries[2]();
    expect(notes.at(-1)).toBe('已复制');
  } finally {
    globalThis.setTimeout = timer;
  }
});
