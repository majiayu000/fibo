// Every state an open conversation can go through under the page, and what the page does.
import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';
import type { Card, Machine, Match, Other } from '../src/remote/types';
import { chatOf } from '../src/ui/found';
import { chatParams } from '../src/ui/others';
import { type Held, type Route, type Target, chatTarget } from '../src/ui/chatTarget';
import { closedWords } from '../src/ui/chatWords';
import { messageTargets } from '../src/ui/sent';
import { type ChatDraft, adoptChatDraft, chatDraft, gatherChatDraft, hasWords, keepChatDraft, moveChatDraft } from '../src/store/chatDraft';

const card = (id: string, session: string | null, over: Partial<Card> = {}) =>
  ({ id, session, agent: session && 'claude', space: 's', tab: '', cwd: '/x', phase: session ? 'idle' : 'shell', ...over }) as Card;
const ended = (session: string, over: Partial<Other> = {}) => ({ session, kind: 'ended', space: 's', detail: 'Agent 已退出', resumable: true, ...over }) as Other;
const machine = (cards: Card[], over: Partial<Machine> = {}) => ({ id: 'm', status: 'online', cards, others: [], quietSpaces: [], spaces: {}, ...over }) as unknown as Machine;

/** One visit: what each list in turn makes of it. */
function visit(route: Route, saved: string | null = null) {
  let held: Held | null = null;
  return (m: Machine | undefined, writing = false, readSession: string | null = null): Target => {
    let at = chatTarget(m, route, held, saved, writing, readSession);
    for (let i = 0; at.held !== held; i++) {
      if (i > 3) throw new Error('never settles');
      held = at.held;
      at = chatTarget(m, route, held, saved, writing, readSession);
    }
    return at;
  };
}
const T = { terminal: 't' };

for (const [entry, terminal] of [['running', 't'], ['reopened', 'r']]) {
  test(`the last conversation chosen from New Task stays selected when ${entry}`, () => {
    const routes = JSON.parse(execFileSync(process.execPath, [new URL('./native/lost-receipts.ts', import.meta.url).pathname], {
      cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
    }));
    const { params } = routes[entry];
    expect(params).toMatchObject({ machine: 'mac', terminal });
    const see = visit(params);
    expect(see(machine([card(terminal, 'A')]))).toMatchObject({ state: 'live', terminal, session: 'A' });
    const replacement = card(terminal, 'B');
    const reused = machine([replacement], { others: [ended('A')] });
    const moved = machine([replacement, card('u', 'A')]);
    expect(visit(params)(moved)).toMatchObject({ state: 'live', terminal: 'u', session: 'A' });
    // Both before the first list and after seeing A's card but before receiving A's history.
    for (const open of [visit(params), see]) {
      const target = open(reused);
      expect(target).toMatchObject({ state: 'ended', session: 'A', taken: replacement });
      expect(target.card).toBeUndefined();
      expect(open(reused, false, 'A')).toMatchObject({ state: 'ended', session: 'A' });
      expect(open(moved, false, 'A')).toMatchObject({ state: 'live', terminal: 'u', session: 'A' });
    }
  });
}

test('/clear still follows a terminal link or a chosen chat whose history has arrived', () => {
  for (const route of [T, { ...T, session: 'A' }]) {
    const see = visit(route);
    see(machine([card('t', 'A')]));
    const cleared = machine([card('t', 'B')], { others: [ended('A')] });
    expect(see(cleared, false, 'session' in route ? 'A' : null)).toMatchObject({ state: 'live', session: 'B' });
  }
});

for (const entry of ['message', 'title']) {
  test(`the terminal is reused between tapping a ${entry} and opening its conversation`, () => {
    const picked = card('t', 'A');
    const m = machine([picked]);
    const route = entry === 'message' ? chatOf(m, { session: 'A', terminal: 't' } as Match) : chatParams(m.id, picked);
    const replacement = card('t', 'B');
    const gone = machine([replacement], { others: [ended('A')] });
    const history = visit(route, 'B')(gone);
    expect(history).toMatchObject({ state: 'ended', session: 'A', other: { session: 'A' }, taken: replacement });
    expect(history.card).toBeUndefined();
    expect(history.pane).toBeUndefined();
    expect(visit(route)(machine([]))).toMatchObject({ state: 'ended', session: 'A' });

    const see = visit(route);
    const moved = card('u', 'A');
    expect(see(machine([replacement, moved]))).toMatchObject({ state: 'live', terminal: 'u', session: 'A', card: moved });
    expect(see(gone)).toMatchObject({ state: 'ended', terminal: 'u', session: 'A' });
  });
}

test('after a move, /clear and unsent words both concern the new terminal', () => {
  const old = card('t', 'B');
  const next = card('u', 'C');
  const see = visit({ ...T, session: 'A' });
  const writing = visit({ ...T, session: 'A' });
  for (const open of [see, writing]) open(machine([old, card('u', 'A')]));
  expect(see(machine([old, next]), false, 'A')).toMatchObject({ state: 'live', terminal: 'u', session: 'C' });
  expect(writing(machine([old, next]), true, 'A')).toMatchObject({ state: 'ended', terminal: 'u', session: 'A', taken: next });
});

for (const when of ['before', 'during']) {
  test(`words written ${when} loading the moved chat cannot be adopted by its successor`, () => {
    const see = visit({ ...T, session: 'A' });
    const from = { machine: 'loading-' + when, device: 'd', terminal: 't', session: 'A' };
    const write = (d: ChatDraft) => ({ ...d, text: 'for A' });
    see(machine([card('t', 'A')]));
    if (when === 'before') keepChatDraft(from, write);
    const moved = see(machine([card('u', 'A')]), hasWords(chatDraft(from)));
    const { draftSession, sendSession } = messageTargets(null, true, moved);
    expect(sendSession).toBeNull();
    const to = { ...from, terminal: moved.terminal, session: draftSession };
    if (moved.card?.session === draftSession) gatherChatDraft(to);
    if (when === 'during') keepChatDraft(to, write);
    const held = { ...from, terminal: moved.held!.terminal, session: moved.held!.session };
    const next = see(machine([card('u', 'C')]), hasWords(chatDraft(held)));
    expect(next).toMatchObject({ state: 'ended', session: 'A', taken: { session: 'C' } });
    const successor = { ...to, session: 'C' };
    adoptChatDraft(successor);
    expect(chatDraft(successor).text).toBe('');
    expect(chatDraft(held).text).toBe('for A');
  });
}

test('an offline card cannot replace the chosen conversation before the first live list', () => {
  const replacement = card('t', 'B');
  for (const cached of [card('t', 'A'), replacement]) {
    const see = visit({ ...T, session: 'A' }, 'B');
    const offline = see(machine([cached], { status: 'offline' }));
    expect(offline.session).toBe('A');
    const expected = cached.session === 'A' ? cached : undefined;
    expect(offline.card).toBe(expected);
    expect(offline.pane).toBe(expected);
    expect(see(machine([replacement]))).toMatchObject({ state: 'ended', session: 'A', taken: replacement });
  }
});

test('its Agent leaves the terminal: the page keeps the conversation and says so', () => {
  const see = visit(T);
  expect(see(machine([card('t', 'A')]))).toMatchObject({ state: 'live', terminal: 't', session: 'A' });
  const m = machine([card('t', null)], { others: [ended('A')] });
  const after = see(m);
  expect(after).toMatchObject({ state: 'ended', terminal: 't', session: 'A', pane: { id: 't' } });
  expect(after.card).toBeUndefined();
  expect(closedWords(after, m, true)).toBe('Agent 已退出');
});

test('its terminal closes: the same, with no terminal to look at', () => {
  const see = visit(T);
  see(machine([card('t', 'A')]));
  const m = machine([], { others: [ended('A', { detail: '终端已关闭' })] });
  const after = see(m);
  expect(after).toMatchObject({ state: 'ended', session: 'A', other: { resumable: true } });
  expect(after.pane).toBeUndefined();
  expect(closedWords(after, m, true)).toBe('终端已关闭');
});

test('another conversation in its terminal is offered, not mixed in', () => {
  const see = visit(T);
  see(machine([card('t', 'A')]));
  see(machine([card('t', null)], { others: [ended('A')] }));
  expect(see(machine([card('t', 'B')], { others: [ended('A')] }))).toMatchObject({ state: 'ended', session: 'A', taken: { session: 'B' } });
});

test('/clear follows the terminal, but never from under words being written', () => {
  const see = visit(T);
  see(machine([card('t', 'A')]));
  expect(see(machine([card('t', 'B')]))).toMatchObject({ state: 'live', session: 'B' });
  const writing = visit(T);
  writing(machine([card('t', 'A')]));
  expect(writing(machine([card('t', 'B')], { others: [ended('A')] }), true)).toMatchObject({ state: 'ended', session: 'A', taken: { session: 'B' } });
});

test('picked back up elsewhere, the page goes along; a host that restarted brings it back in place', () => {
  const see = visit(T);
  see(machine([card('t', 'A')]));
  see(machine([], { others: [ended('A')] }));
  expect(see(machine([card('u', 'A')]))).toMatchObject({ state: 'live', terminal: 'u', session: 'A' });
  expect(see(machine([card('u', null)]))).toMatchObject({ state: 'ended' });
  expect(see(machine([card('u', 'A')]))).toMatchObject({ state: 'live', terminal: 'u' });
});

test('its space is put aside: said as that, and taken back it goes on', () => {
  for (const [from, quiet] of [[card('t', 'A'), 's'], [card('t', 'A', { home: 'tab-space' }), 'tab-space']] as const) {
    const see = visit(T);
    see(machine([from]));
    const m = machine([], { quietSpaces: [{ id: quiet, name: '甲', cwd: '' }] });
    expect(see(m)).toMatchObject({ state: 'aside', session: 'A', aside: { id: quiet } });
    expect(see(machine([from]))).toMatchObject({ state: 'live', session: 'A' });
  }
  // One with no terminal goes with its space too.
  const alone = visit({ session: 'A' });
  alone(machine([], { others: [ended('A')] }));
  expect(alone(machine([], { quietSpaces: [{ id: 's', name: '甲', cwd: '' }] })).state).toBe('aside');
  // Another space put aside says nothing of a closed terminal.
  const closed = visit(T);
  closed(machine([card('t', 'A')]));
  expect(closed(machine([], { others: [ended('A')], quietSpaces: [{ id: 'z', name: '乙', cwd: '' }] })).state).toBe('ended');
});

test('opened by session alone: its terminal while one runs it, else read-only', () => {
  expect(visit({ session: 'A' })(machine([card('t', 'A')]))).toMatchObject({ state: 'live', terminal: 't', session: 'A' });
  const fromHistory = visit({ session: 'A' });
  fromHistory(machine([card('t', 'A')], { status: 'offline' }));
  expect(fromHistory(machine([card('t', 'B')]))).toMatchObject({ state: 'ended', session: 'A', terminal: 't' });
  const bg = ended('A', { kind: 'background', status_label: '等你回答', detail: '用哪个？' });
  const m = machine([], { others: [bg] });
  const at = visit({ session: 'A' })(m);
  expect(at).toMatchObject({ state: 'ended', terminal: '', session: 'A' });
  expect(closedWords(at, m, true)).toBe('它在电脑后台里跑，没有终端；接着聊会把它接到一个终端里\n等你回答 · 用哪个？');
  // Even one the computer no longer lists can be read.
  expect(visit({ session: 'gone' })(machine([]))).toMatchObject({ state: 'ended', session: 'gone' });
});

test('a link to a terminal since closed reads what this phone last saw there', () => {
  expect(visit(T, 'A')(machine([], { others: [ended('A')] }))).toMatchObject({ state: 'ended', session: 'A' });
  expect(visit(T, 'A')(machine([card('t', null)], { others: [ended('A')] }))).toMatchObject({ state: 'ended', session: 'A' });
  // Not over what runs there now, or is starting.
  expect(visit(T, 'A')(machine([card('t', 'B')]))).toMatchObject({ state: 'live', session: 'B' });
  expect(visit(T, 'A')(machine([card('t', null, { agent: 'claude' })], { others: [ended('A')] }))).toMatchObject({ state: 'live', session: null });
  expect(visit(T)(machine([])).state).toBe('closed');
});

test('接着聊 waits on its own conversation while the Agent starts, and says when it does not', () => {
  const launch = (state: string) => card('u', null, { launch: { state, agent: 'claude', agent_name: 'Claude Code', label: '', line: 'Claude Code 没启动起来 · 退出码 1', session: 'A' } as Card['launch'] });
  const see = visit({ terminal: 'u', session: 'A' });
  expect(see(machine([launch('starting')]))).toMatchObject({ state: 'live', terminal: 'u', session: 'A' });
  const m = machine([launch('failed')], { others: [ended('A')] });
  const failed = see(m);
  expect(failed).toMatchObject({ state: 'ended', session: 'A', other: { resumable: true } });
  expect(closedWords(failed, m, true)).toContain('没启动起来');
});

test('away, the page is what it was', () => {
  expect(visit(T)(undefined)).toMatchObject({ state: 'live', session: undefined });
  const see = visit(T);
  see(machine([card('t', 'A')]));
  expect(see(machine([card('t', 'A')], { status: 'offline' }))).toMatchObject({ state: 'live', session: 'A' });
});

test('a failed resume belongs to that terminal and conversation even outside the recent list', () => {
  const why = 'thread/resume failed: serverShuttingDown';
  const failed = (session?: string) => card('t', null, { launch: { state: 'failed', line: why, session } as Card['launch'] });
  const see = visit({ terminal: 't', session: 'A' });
  const words = (m: Machine) => closedWords(see(m), m, false);
  expect(words(machine([failed('A')]))).toBe(why);
  expect(words(machine([failed('B')]))).not.toContain(why);
  expect(words(machine([failed()]))).not.toContain(why);
  see(machine([failed('A'), card('u', 'A')]));
  expect(words(machine([failed('A'), card('u', null)], { others: [ended('A')] }))).toBe('Agent 已退出');
});

test('an old computer sends no others: the messages stay and nothing it cannot do is offered', () => {
  const see = visit(T);
  see(machine([card('t', 'A')], { others: undefined, quietSpaces: undefined }));
  const m = machine([], { others: undefined, quietSpaces: undefined });
  const at = see(m);
  expect(at).toMatchObject({ state: 'ended', session: 'A' });
  expect(at.other).toBeUndefined();
  expect(closedWords(at, m, true)).toBe('这个终端已经关了');
});

test('a draft goes with its conversation to the terminal it is picked up in, and to no other', () => {
  const from = { machine: 'm', device: 'd', terminal: 't', session: 'A' };
  const to = { ...from, terminal: 'u' };
  keepChatDraft(from, (d) => ({ ...d, text: '还没发的话' }));
  expect(chatDraft({ ...from, session: 'B' }).text).toBe('');
  moveChatDraft(from, to);
  expect([chatDraft(from).text, chatDraft(to).text]).toEqual(['', '还没发的话']);
  // What is already in that box is not written over.
  keepChatDraft(from, (d) => ({ ...d, text: '第二句' }));
  moveChatDraft(from, to);
  expect(chatDraft(to)).toMatchObject({ text: '还没发的话', saved: [{ text: '第二句' }] });
});

test('opening waits for the post-receipt list before binding a cache, a resume or a writable card', () => {
  const newChat = visit(T, 'old');
  const resume = visit({ ...T, session: 'expected' });
  for (const see of [newChat, resume]) {
    for (const cards of [[], [card('t', 'stale')]]) {
      expect(see(machine(cards, { opening: ['t'] }))).toEqual({ state: 'opening', terminal: 't', session: null, held: null });
    }
    expect(see(machine([card('t', 'expected')], { opening: ['other'] }))).toMatchObject({ state: 'live', session: 'expected' });
  }
  expect(visit(T)(machine([]))).toMatchObject({ state: 'closed' });
});
