import { expect, test } from 'bun:test';
import type { AgentChoice, AgentChoices } from '../src/remote/types';
import { cannotSend, cannotStart, LEGACY, listed, modelLabel, modelRows, pickAgent, pickedEffort, pickModel } from '../src/ui/agentPick';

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

const model = (key: string, efforts: string[] = [], older = false) => ({ key, label: key.toUpperCase(), detail: '', efforts, older });

test('a model picked for another Agent or computer is no pick here', () => {
  const codex = a('codex', { models: [model('sol', ['low', 'ultra']), model('luna', ['low'])], default_model: 'sol' });
  expect(pickModel(codex, 'luna')?.key).toBe('luna');
  expect(pickModel(codex, 'opus')).toBeUndefined();
  expect(pickModel(codex)).toBeUndefined();
  expect(pickModel(a('grok'), 'sol')).toBeUndefined();
  // A level goes with the model it will start on, the computer's default included.
  expect(pickedEffort(codex, undefined, 'ultra')).toBe('ultra');
  expect(pickedEffort(codex, 'luna', 'ultra')).toBeUndefined();
  expect(pickedEffort(codex, 'luna', 'low')).toBe('low');
});

test('the tag names the model it will start on, or none when the computer does not say', () => {
  const claude = a('claude', { models: [model('claude-opus-5-6')], default_model: 'claude-opus-5-6' });
  expect(modelLabel(claude)).toBe('CLAUDE-OPUS-5-6');
  // Its settings name one the list has not.
  expect(modelLabel({ ...claude, default_model: 'claude-sonnet-4-6' })).toBe('Sonnet 4.6');
  expect(modelLabel({ ...claude, default_model: null })).toBeNull();
  expect(modelLabel(a('grok'))).toBeNull();
});

test('the default is marked on its own row, and picking it says nothing', () => {
  const claude = a('claude', { models: [model('opus'), model('haiku'), model('old', [], true), model('older', [], true)], default_model: 'opus' });
  const see = (agent: AgentChoice, wanted?: string, older = false) => {
    const { rows, hidden } = modelRows(agent, wanted, older);
    return [rows.map((r) => `${r.on ? '*' : ''}${r.label}${r.byDefault ? '=' : ''}${r.key ?? '-'}`).join(' '), hidden];
  };
  expect(see(claude)).toEqual(['*OPUS=- HAIKUhaiku', 2]);
  expect(see(claude, 'haiku')).toEqual(['OPUS=- *HAIKUhaiku', 2]);
  // What it starts on is never among those held back.
  expect(see(claude, 'old')).toEqual(['OPUS=- HAIKUhaiku *OLDold', 1]);
  expect(see({ ...claude, default_model: 'older' })).toEqual(['OPUSopus HAIKUhaiku *OLDER=-', 1]);
  expect(see(claude, undefined, true)[1]).toBe(0);
  // One its list has not, or none it names: a row for it.
  expect(see({ ...claude, default_model: 'mine' })).toEqual(['*=- OPUSopus HAIKUhaiku', 2]);
  expect(see({ ...claude, default_model: null }, 'opus')).toEqual(['=- *OPUSopus HAIKUhaiku', 2]);
});
