import { expect, test } from 'bun:test';
import type { AgentChoice, AgentChoices } from '../src/remote/types';
import { cannotSend, cannotStart, LEGACY, listed, pickAgent } from '../src/ui/agentPick';

const a = (id: string, o: Partial<AgentChoice> = {}): AgentChoice => ({ id, name: id, installed: true, message: true, images: false, last: true, last_message: true, ...o });
const mac: AgentChoices = { default: 'gemini', agents: [a('codex', { images: true }), a('claude', { installed: false }), a('grok'), a('gemini'), a('kimi', { message: false })] };

test('nothing picked starts the computer\'s default', () => {
  expect(pickAgent(mac)?.id).toBe('gemini');
  expect(pickAgent(mac, 'grok')?.id).toBe('grok');
});

test('another computer does not keep an Agent it cannot start', () => {
  const other: AgentChoices = { default: 'codex', agents: [a('codex'), a('grok', { installed: false })] };
  expect(pickAgent(other, 'grok')?.id).toBe('codex');
  expect(pickAgent(other, 'my-own')?.id).toBe('codex');
  expect(pickAgent({ ...other, default: 'grok' })?.id).toBe('codex');
  expect(pickAgent({ default: 'x', agents: [a('x', { installed: false })] })).toBeUndefined();
});

test('those that cannot start stay listed, last, with the reason', () => {
  expect(listed(mac).map((x) => [x.id, !!cannotStart(x)])).toEqual([
    ['codex', false], ['grok', false], ['gemini', false], ['claude', true], ['kimi', true],
  ]);
  expect(cannotStart(a('x', { installed: null }))).toBeNull();
});

test('an old computer offers the two it always did', () => {
  expect(LEGACY.agents.map((x) => x.id)).toEqual(['claude', 'codex']);
  expect(pickAgent(LEGACY)?.id).toBe('claude');
  expect(pickAgent(LEGACY, 'codex')?.id).toBe('codex');
  expect(pickAgent(LEGACY, 'grok')?.id).toBe('claude');
});

test('pictures and words an Agent cannot take are refused, never dropped', () => {
  const send = (o: object) => ({ text: '', pictures: 0, resuming: false, canPicture: true, ...o });
  expect(cannotSend(a('codex', { images: true }), send({ pictures: 1 }))).toBeNull();
  expect(cannotSend(a('grok'), send({ pictures: 1, canPicture: false }))).toContain('grok');
  const opencode = a('opencode', { last_message: false });
  expect(cannotSend(opencode, send({ text: 'hi', resuming: true }))).toContain('opencode');
  expect(cannotSend(opencode, send({ resuming: true }))).toBeNull();
  expect(cannotSend(opencode, send({ text: 'hi' }))).toBeNull();
});
