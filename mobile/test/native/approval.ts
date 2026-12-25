import { beforeEach, expect, mock, test } from 'bun:test';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import type { PressableProps } from 'react-native';
import { rn } from '../rn';
import type { Card, Machine } from '../../src/remote/hub';
import { askFrom } from '../../src/ui/parse';
import { setLanguage } from '../../src/i18n';
import { chatDraft, forgetChatDraft, keepChatDraft } from '../../src/store/chatDraft';

setLanguage('zh');
const buttons: PressableProps[] = [];
mock.module('react-native', () => rn({
  View: 'div', Text: 'span',
  Pressable: (p: PressableProps) => { buttons.push(p); return null; },
}));
mock.module('../../src/ui/icons', () => ({ Icon: () => null }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}) }));
let settings: () => Promise<{ confirmDanger: boolean }>;
mock.module('../../src/store/settings', () => ({ readSettings: () => settings() }));
const target = { machine: 'm', device: 'pair', terminal: 't', session: 's' };
const terminal: Card = { id: 't', space: 'space', tab: 'tab', cwd: '/tmp/example', phase: 'waiting' };
const card: Card = { ...terminal, session: 's', approval: 'approve?', wait_instance: 'a' };
const ask = { ...askFrom(null, 'approve?'), device: 'pair', instance: 'a' };
const question = { text: 'approve?', instance: 'a' };
const options = { device: 'pair', capability: 'approvalscope' };
let machine: Machine;
let sent: { op: string; fields: unknown; options: unknown }[];
let answer: (() => Promise<void>) | undefined;
mock.module('../../src/remote/hub', () => ({
  NOT_YET: 'old',
  write: async (_machine: string, op: string, fields: unknown, options: unknown) => {
    sent.push({ op, fields, options });
    if (op === 'answer') await answer?.();
    if (op === 'outcome') return { version: 'receipt' };
  },
  refresh() {},
  supports: (m: Machine, op: string) => m.status === 'online' && m.ops.includes(op),
  remote: () => null,
  getMachine: () => machine,
}));
const { approve, answerFirst, canAnswer, deny, pressWaitKey, saveExplanation, settle } = await import('../../src/actions');

const { ChatCompletion } = await import('../../src/ui/completion');
const { stopTurn } = await import('../../src/remote/agentControl');

beforeEach(() => {
  sent = [];
  settings = async () => ({ confirmDanger: false });
  answer = undefined;
  machine = { status: 'online', link: { device: 'pair' }, cards: [{ ...card }], ops: ['answer', 'approvalscope', 'keys', 'send'] } as Machine;
  forgetChatDraft('m');
});

function completion(m: Machine, c: Card) {
  buttons.length = 0;
  renderToStaticMarkup(createElement(ChatCompletion, { m, c }));
  return buttons[0];
}

test('the visible completion action belongs to a writable review, never a live prompt or cached card', async () => {
  machine.ops = ['outcome'];
  const review: Card = { ...terminal, phase: 'idle', status: 'review', session: 's', turn: 'one', outcome_seen: 'Open', outcome_version: 'v1' };
  const button = completion(machine, review);
  expect(button.accessibilityLabel).toBe('标记完成');
  expect(button.accessibilityRole).toBe('button');
  // The capsule at the top right, not the bar across the screen it was: 36 pt drawn, 44 to the finger.
  const look = (button.style as (s: { pressed: boolean }) => { minHeight: number })({ pressed: false });
  expect([look.minHeight, button.hitSlop]).toEqual([36, 4]);
  const event = {} as Parameters<NonNullable<PressableProps['onPress']>>[0];
  await Promise.all([button.onPress!(event), button.onPress!(event)]);
  expect(sent).toHaveLength(1);
  expect(sent[0].fields).toMatchObject({ session: 's', turn: 'one', next_outcome: 'Completed' });
  for (const change of [
    { status: 'running' }, { status: 'waiting' }, { status: null }, { phase: 'working' }, { phase: 'waiting' },
    { approval: 'allow?' }, { status: 'closed', outcome_seen: 'Completed' },
    { session: null }, { outcome_seen: undefined }, { outcome_version: null },
  ] satisfies Partial<Card>[]) expect(completion(machine, { ...review, ...change })).toBeUndefined();
  // Everything else the computer's own panes offer it on (`Status::offers_complete`).
  for (const status of ['error', 'paused', 'stale', 'fresh', 'background', 'deferred']) {
    expect(completion(machine, { ...review, status })?.accessibilityLabel).toBe('标记完成');
  }
  expect(completion({ ...machine, status: 'offline' }, review)).toBeUndefined();
  expect(completion({ ...machine, role: 'view', ops: [] }, review)).toBeUndefined();
});

test('mark done and undo target the displayed pairing and restore the exact reminder from this turn', async () => {
  const m = { ...machine, id: 'm', ops: ['outcome'] };
  const reminder = { Deferred: { reason: 'later', until: 800 } };
  const c: Card = { ...terminal, phase: 'idle', status: 'deferred', session: 's', turn: 'one', outcome_seen: reminder, outcome_version: 'v1' };
  expect(completion(m, c).accessibilityLabel).toBe('标记完成');
  const receipt = await settle(m, c, 'Completed');
  expect(receipt).toEqual({ before: reminder, after: 'Completed', version: 'receipt' });
  machine = { ...machine, link: { ...machine.link, device: 'replaced' } };
  await settle(m, { ...c, outcome_seen: receipt!.after, outcome_version: receipt!.version }, receipt!.before);
  const target = { op: 'outcome', options: { device: 'pair', capability: 'outcome' } };
  expect(sent).toEqual([
    { ...target, fields: { session: 's', turn: 'one', seen: reminder, version: 'v1', next_outcome: 'Completed' } },
    { ...target, fields: { session: 's', turn: 'one', seen: 'Completed', version: 'receipt', next_outcome: reminder } },
  ]);
});

test('a stop names the original execution without a legacy turn field, even if the card refreshes', async () => {
  machine.ops = ['agentcontrol', 'stop'];
  const original = { ...card, turn: 'turn', run: 'first' };
  machine.cards = [{ ...original, run: 'replacement' }];
  await stopTurn('m', 'pair', original);
  expect(sent).toEqual([{
    op: 'stop', options: { device: 'pair', capability: 'agentcontrol' },
    fields: { terminal: 't', session: 's', running_turn: 'turn', run: 'first' },
  }]);
  await expect(stopTurn('m', 'pair', { ...original, run: undefined })).rejects.toThrow('无法确认');
  machine.link.device = 'new';
  await expect(stopTurn('m', 'pair', original)).rejects.toThrow('无法确认');
  expect(sent).toHaveLength(1);
});

for (const op of ['trust', 'update', 'hooks'] as const) {
  const shown: Card = {
    ...terminal, wait_instance: 'first',
    ...(op === 'trust' ? { trust: { question: 'Trust?', folder: terminal.cwd } } : { [op]: { question: 'Update?' } }),
  };

  test(op + ' binds the original pairing and startup prompt, even before a conversation exists', async () => {
    machine.ops = [op];
    machine.cards = [shown];
    await answerFirst('m', shown, op, false, 'pair');
    expect(sent).toEqual([{
      op, options: { device: 'pair', capability: op },
      fields: {
        terminal: 't', ...(op === 'trust' ? { folder: terminal.cwd } : {}),
        [op]: { accept: false, instance: 'first' },
      },
    }]);
  });

  test(op + ' cannot follow identical wording onto a new prompt, old host or new pairing', async () => {
    machine.ops = [op];
    machine.cards = [{ ...shown, wait_instance: 'again' }];
    await expect(answerFirst('m', shown, op, true, 'pair')).rejects.toThrow('问题已变化');
    const old = { ...shown, wait_instance: undefined };
    machine.cards = [old];
    await expect(answerFirst('m', old, op, true, 'pair')).rejects.toThrow('问题已变化');
    machine.cards = [shown];
    machine.link.device = 'another';
    await expect(answerFirst('m', shown, op, true, 'pair')).rejects.toThrow('问题已变化');
    expect(sent).toHaveLength(0);
  });
}

test('hooks to review can be left out on a resumed conversation, an update offer cannot', async () => {
  machine.ops = ['hooks', 'update'];
  const shown = (op: 'hooks' | 'update'): Card => ({ ...terminal, session: 's', wait_instance: 'one', [op]: { question: '?' } });
  machine.cards = [shown('hooks')];
  await answerFirst('m', machine.cards[0], 'hooks', false, 'pair');
  expect(sent).toHaveLength(1);
  machine.cards = [shown('update')];
  await expect(answerFirst('m', machine.cards[0], 'update', false, 'pair')).rejects.toThrow('问题已变化');
});

test('a concurrent allow blocks denial and saves no explanation', async () => {
  const write = Promise.withResolvers<void>();
  answer = () => write.promise;
  const allowing = approve('m', card, ask);
  await Bun.sleep(0);
  expect(await deny('m', card, ask, 'do not run')).toBe(false);
  expect(sent).toEqual([{
    op: 'answer', options,
    fields: { terminal: 't', session: 's', turn: '', question, subject: '', detail: '', allow: true },
  }]);
  expect(chatDraft(target).text).toBe('');
  write.resolve();
  expect(await allowing).toBe(true);
});

test('the exact conversation, turn, prompt and scope travel with the answer', async () => {
  const shown = { ...ask, ...askFrom({ subject: 'notes.txt', detail: 'new note', always: 'remember choice' }, 'approve?') };
  machine.cards = [{ ...card, turn: 'round-2' }];
  expect(await approve('m', machine.cards[0], shown, true)).toBe(true);
  expect(sent).toEqual([{
    op: 'answer', options,
    fields: {
      terminal: 't', session: 's', turn: 'round-2', question, allow: true,
      subject: 'notes.txt', detail: 'new note', always: true, always_label: 'remember choice',
    },
  }]);
});

test('an approval whose last read failed stays to look at and cannot be answered', async () => {
  const { unanswerable } = await import('../../src/remote/askRead');
  expect(canAnswer(machine, card, ask)).toBe(true);
  const shown = unanswerable({ ...ask, subject: 'rm notes.txt' });
  expect(shown.subject).toBe('rm notes.txt');
  expect(canAnswer(machine, card, shown)).toBe(false);
  await expect(approve('m', card, shown)).rejects.toThrow('审批所属');
  expect(sent).toHaveLength(0);
});

test('no fallback to text or a bare approval when the observation is missing', async () => {
  for (const old of [{ ...card, session: undefined }, { ...card, wait_instance: undefined }]) {
    expect(canAnswer(machine, old, ask)).toBe(false);
    await expect(deny('m', old, ask)).rejects.toThrow('审批所属');
  }
  await expect(approve('m', card, { ...ask, instance: undefined })).rejects.toThrow('审批所属');
  expect(sent).toHaveLength(0);
});

for (const [name, change] of Object.entries({
  'same words on another request': () => { machine.cards[0].wait_instance = 'b'; },
  'another turn': () => { machine.cards[0].turn = 'second'; },
  'another conversation': () => { machine.cards[0].session = 'later'; },
  'a new pairing': () => { machine.link.device = 'new'; },
  'a downgrade to view only': () => { machine.ops = []; },
})) {
  test('a pending confirmation does not follow ' + name, async () => {
    const reading = Promise.withResolvers<{ confirmDanger: boolean }>();
    settings = () => reading.promise;
    const allowing = approve('m', card, ask);
    change();
    reading.resolve({ confirmDanger: false });
    await expect(allowing).rejects.toThrow('审批已变化');
    expect(canAnswer(machine, card, ask)).toBe(false);
    expect(sent).toHaveLength(0);
  });
}

test('failed denial sends no explanation and leaves recovery to the still-open editor', async () => {
  answer = async () => { throw new Error('refused'); };
  await expect(deny('m', card, ask, 'stop')).rejects.toThrow('refused');
  expect(sent.map(x => x.op)).toEqual(['answer']);
  expect(chatDraft(target).text).toBe('');
});

test('the note stays with the original conversation even when another appears during a write', async () => {
  keepChatDraft(target, () => ({ text: 'my edit', pictures: [] }));
  answer = async () => { machine.cards[0].session = 'later'; };
  expect(await deny('m', card, ask, 'please explain')).toBe(true);
  expect(sent.map(x => x.op)).toEqual(['answer']);
  expect(chatDraft(target)).toEqual({ text: 'my edit', pictures: [], saved: [{ text: 'please explain', pictures: [] }] });
  expect(chatDraft({ ...target, session: 'later' }).text).toBe('');
});

test('a stale dialog can save in the original chat without answering the next question', () => {
  machine.cards[0].wait_instance = 'b';
  machine.ops = [];
  saveExplanation('m', card, ask, 'stop');
  expect(chatDraft(target).text).toBe('stop');
  expect(sent).toHaveLength(0);
});

test('a new pairing receives neither a draft nor a write from the previous one', async () => {
  answer = async () => { machine.link.device = 'new'; };
  await expect(deny('m', card, ask, 'stop')).rejects.toThrow('审批已拒绝');
  expect(() => saveExplanation('m', card, ask, 'stop')).toThrow('请复制');
  expect(chatDraft(target).text).toBe('');
  expect(chatDraft({ ...target, device: 'new' }).text).toBe('');
  expect(sent.map(x => x.op)).toEqual(['answer']);
});

test('a startup prompt has no target for a delayed Enter, even before the conversation starts', async () => {
  const shell: Card = { ...terminal, agent: 'codex', phase: 'shell' };
  machine.cards = [shell];
  await expect(pressWaitKey('m', 'pair', shell, 'enter')).rejects.toThrow('问题已变化');
  expect(sent).toHaveLength(0);
});

test('one wait choice carries the observation, never a delayed text or enter', async () => {
  const menu = { ...card, approval: undefined, waiting: 'one or two?', turn: '1' };
  machine.cards = [{ ...menu }];
  await pressWaitKey('m', 'pair', menu, '2');
  expect(sent).toEqual([{
    op: 'keys', options: { device: 'pair', capability: 'keys' },
    fields: { terminal: 't', keys: { session: 's', turn: '1', key: '2', instance: 'a' } },
  }]);
  machine.cards[0].wait_instance = 'b';
  await expect(pressWaitKey('m', 'pair', menu, '2')).rejects.toThrow('问题已变化');
  machine.cards[0].wait_instance = undefined;
  await expect(pressWaitKey('m', 'pair', machine.cards[0], '2')).rejects.toThrow('问题已变化');
  expect(sent).toHaveLength(1);
});

test('text answers name the displayed question and cannot become a key or follow a new target', async () => {
  const shown: Card = { ...terminal, wait_kind: 'question', waiting: 'Which?', session: 's', turn: 'u', wait_instance: 'q1' };
  machine.cards = [shown];
  await pressWaitKey('m', 'pair', shown, { answer: 'Both' });
  expect(sent).toEqual([{
    op: 'keys', fields: { terminal: 't', keys: { session: 's', turn: 'u', instance: 'q1', answer: 'Both' } },
    options: { device: 'pair', capability: 'keys' },
  }]);
  for (const change of [{ wait_instance: 'q2' }, { turn: 'new' }, { session: 'new' }, { approval: 'Allow?' }, { wait_kind: 'choices' as const }]) {
    machine.cards = [{ ...shown, ...change }];
    await expect(pressWaitKey('m', 'pair', shown, { answer: '2' })).rejects.toThrow();
  }
  // Claude's menu takes them once the computer says it has a row for them, and not otherwise.
  const menu: Card = { ...shown, wait_kind: 'choices' };
  machine.cards = [menu];
  await expect(pressWaitKey('m', 'pair', menu, { answer: 'Green' })).rejects.toThrow();
  const own = { ...menu, own_answer: true };
  machine.cards = [own];
  await pressWaitKey('m', 'pair', own, { answer: 'Green' });
  expect(sent.pop()!.fields).toEqual({ terminal: 't', keys: { session: 's', turn: 'u', instance: 'q1', answer: 'Green' } });
  machine.cards = [shown];
  await expect(pressWaitKey('m', 'wrong', shown, { answer: 'Both' })).rejects.toThrow();
  expect(sent).toHaveLength(1);
});
