// What the computer has and a phone's list of cards used to leave out: under a conversation's
// last message, and through the list's own delta.
import './lang';
import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { EN } from '../src/locales/en';
import type { Remote } from '../src/remote/client';
import { readSnapshot } from '../src/remote/snapshot';
import type { Card, Subagent } from '../src/remote/types';
import { chatFacts, ranFor } from '../src/ui/facts';

const card = (more: Partial<Card>): Card => ({ id: 'a', space: 's', tab: '', cwd: '/w', phase: 'idle', agent: 'claude', ...more });
const sub = (id: string, started: number, ended: number | null, more: Partial<Subagent> = {}): Subagent => ({ id, name: id, started, ended, ...more } as Subagent);

test('a failed turn shows its whole error, still there with the computer away; no other state does', () => {
  const failed = card({ status: 'error', doing: '额度用完', error: 'API Error: 529\nat x' });
  expect(chatFacts(failed, true)).toEqual({ error: 'API Error: 529\nat x', line: '', subagents: null });
  expect(chatFacts(failed, false)?.error).toBe('API Error: 529\nat x');
  expect(chatFacts(card({ status: 'review', error: 'old' }), true)).toBeNull();
  // An older computer sends none.
  expect(chatFacts(card({ status: 'error' }), true)).toBeNull();
  expect(chatFacts(undefined, true)).toBeNull();
});

test('a stopped turn says what wakes it or what it left; a running one says it in its own line', () => {
  for (const status of ['background', 'review', 'paused']) {
    expect(chatFacts(card({ status, doing: '后台留着 1 个服务' }), true)?.line).toBe('后台留着 1 个服务');
  }
  expect(chatFacts(card({ status: 'running', doing: '运行 cargo test' }), true)).toBeNull();
  expect(chatFacts(card({ status: 'review', doing: '后台留着 1 个服务' }), false)).toBeNull();
});

test('subagents list what runs first, then what stopped, then the last to end', () => {
  const list = [sub('old', 1, 5), sub('late', 2, 9), sub('cut', 3, 4, { stopped: true }), sub('new', 8, null), sub('long', 6, null)];
  const at = (status: string) => chatFacts(card({ status, subagents: list, subagents_line: '子代理 2 在跑' }), true)?.subagents;
  expect(at('running')?.list.map((s) => s.id)).toEqual(['long', 'new', 'cut', 'late', 'old']);
  expect(at('background')?.live).toBe(true);
  expect(at('review')?.live).toBe(false);
  // Left unfinished by a session that is over, it counts no time.
  expect(ranFor(list[4], true, 66)).toBe(60_000);
  expect(ranFor(list[4], false, 66)).toBeUndefined();
  expect(ranFor(list[0], false, 66)).toBe(4000);
  // A workflow alone has its own line; an older computer sends no line of theirs.
  const flow = [sub('w', 1, null, { workflow: {} as never })];
  expect(chatFacts(card({ status: 'running', subagents: flow, subagents_line: 'x' }), true)).toBeNull();
  expect(chatFacts(card({ status: 'running', subagents: list }), true)).toBeNull();
});

test('a subagent that was cut off reads as it does on the computer', () => {
  const core = readFileSync(new URL('../../crates/fibo-core/locales/en/sidebar.toml', import.meta.url), 'utf8');
  expect(core).toContain(`"中断" = "${EN['中断'] as string}"`);
});

test('a warning and a waiting count arrive, stay through a silent delta, and are taken back', async () => {
  const replies: unknown[] = [
    { rev: 1, order: [], changed: [], quiet: [{ id: 'q', name: 'q', waiting: 1 }], warnings: ['w'] },
    { rev: 2 },
    { rev: 3, quiet: [{ id: 'q', name: 'q', waiting: 2 }], warnings: [] },
    // The computer went back to an older version: a first, whole reply that has neither.
    { rev: 1, order: [], changed: [], quiet: [{ id: 'q', name: 'q' }] },
  ];
  const r = { request: async () => replies.shift() } as unknown as Remote;
  let have = {} as Parameters<typeof readSnapshot>[4];
  const read = async (since?: number) => {
    const snap = await readSnapshot(r, ['cards'], 'mac', since ? { rev: since, cards: [] } : undefined, have);
    have = { ...have!, ...snap!.fields };
    return [have.warnings, have.quietSpaces?.[0].waiting];
  };
  expect(await read()).toEqual([['w'], 1]);
  expect(await read(1)).toEqual([['w'], 1]);
  expect(await read(2)).toEqual([[], 2]);
  have = { ...have!, warnings: ['stale'] };
  expect(await read()).toEqual([[], undefined]);
});

test('the page draws the error with a copy button and opens the subagents on a tap', () => {
  const output = execFileSync(process.execPath, [new URL('./native/chat-facts.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  expect(JSON.parse(output)).toEqual({
    folded: ['boom', '复制错误', '后台留着 1 个服务', '子代理 1 在跑 · 1 中断 · 1 完成', '看有哪些'],
    selectable: true,
    copied: ['boom'],
    opened: ['·', 'reader', '还没结束 · 1 分钟', '✗', 'cut', '中断 · 3 秒', '✓', 'done', '2 秒'],
  });
});
