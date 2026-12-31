// Words said or written while something else goes on are kept: the real Composer and new-task
// page, with only what they reach outside themselves replaced.
import { mock } from 'bun:test';
import assert from 'node:assert/strict';
import { rn } from '../rn';

const React = await import('react');
const refs: { current: unknown }[] = [];
let refIndex = 0;
const cleanups: (() => void)[] = [];
mock.module('react', () => ({
  ...React,
  useEffect: () => undefined,
  useLayoutEffect: () => undefined,
  useState: (initial: unknown) => [typeof initial === 'function' ? initial() : initial, () => undefined],
  useRef: (value: unknown) => refs[refIndex++] ??= { current: value },
  useMemo: (make: () => unknown) => make(),
  useCallback: (f: unknown) => f,
  useSyncExternalStore: (_subscribe: unknown, get: () => unknown) => get(),
}));
const parts = Object.fromEntries(['View', 'Text', 'TextInput', 'Pressable', 'Image', 'ScrollView', 'Keyboard'].map((n) => [n, n]));
mock.module('react-native', () => rn({ ...parts, StyleSheet: { create: (s: unknown) => s, hairlineWidth: 1 } }));
mock.module('expo-router', () => ({
  router: { replace: () => undefined, back: () => undefined, push: () => undefined },
  useFocusEffect: (run: () => () => void) => { cleanups.push(run()); },
}));
const notices: string[] = [];
mock.module('../../src/actions', () => ({ confirm: async () => false, oops: (m: string) => notices.push(m) }));
let said: (text: string) => void = () => undefined;
mock.module('../../src/ui/holdtalk', () => ({
  useHold: (_d: unknown, on: { said: typeof said }) => { said = on.said; return { shown: false, away: false, handlers: {} }; },
  VoiceGlow: 'VoiceGlow',
}));
mock.module('../../src/ui/dictation', () => ({ useDictation: () => ({ can: true, cancel: () => undefined }) }));
mock.module('../../src/ui/startsheet', () => ({ StartSheet: 'StartSheet' }));
mock.module('../../src/ui/attachsheet', () => ({ AttachSheet: 'AttachSheet' }));
mock.module('../../src/ui/icons', () => ({ Icon: 'Icon' }));
mock.module('../../src/ui/keyboard', () => ({ useBottomOverKeyboard: () => 0, KeyboardSafe: 'KeyboardSafe' }));
mock.module('../../src/ui/kit', () => ({ noOutline: {}, mono: {}, Label: 'Label', Nav: 'Nav', Notice: 'Notice', Switch: 'Switch' }));
mock.module('../../src/ui/pictures', () => ({ MAX_PICTURES: 4, pick: async () => null }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}), ago: () => '' }));
mock.module('../../src/ui/spacefield', () => ({ SpaceField: 'SpaceField' }));
mock.module('../../src/store/kv', () => ({ remembered: (_k: string, v: object) => ({ get: () => v, set: () => undefined, subscribe: () => () => undefined }) }));
mock.module('../../src/store/sentPictures', () => ({ rememberSent: () => undefined }));
const machine = { id: 'mac', status: 'online', link: { device: 'pair' }, ops: ['open'], cards: [], spaceList: [] };
const writes: { op: string; agent?: unknown; model?: unknown; effort?: unknown }[] = [];
let fail: (e: Error) => void = () => undefined;
mock.module('../../src/remote/hub', () => ({
  useHub: () => ({ machines: [machine] }),
  getMachine: () => machine,
  refresh: async () => undefined,
  remote: () => null,
  speaksV2: () => true,
  supports: (_m: unknown, op: string) => machine.ops.includes(op),
  transcribe: async () => '',
  write: (_m: string, op: string, f: { agent?: unknown; model?: unknown; effort?: unknown }) => new Promise((_done, no) => {
    writes.push({ op, agent: f.agent, ...('model' in f && { model: f.model }), ...('effort' in f && { effort: f.effort }) });
    fail = no;
  }),
}));

type Node = { type?: unknown; props?: Record<string, unknown> };
function find(node: unknown, type: unknown, label = ''): Node | undefined {
  if (Array.isArray(node)) return node.map((n) => find(n, type, label)).find(Boolean);
  if (!node || typeof node !== 'object') return undefined;
  const n = node as Node;
  if (n.type === type && String(n.props?.accessibilityLabel ?? '').includes(label)) return n;
  return find(n.props?.children, type, label);
}

const { Composer } = await import('../../src/ui/composer');
const sent: string[] = [];
const kept: string[] = [];
let arrive: (ok: boolean) => void = () => undefined;
Composer({
  agent: 'Codex', running: false, canStop: false, offline: false, onStop: () => undefined, voiceOwner: () => null,
  onSend: (text: string) => { sent.push(text); return new Promise<boolean>((done) => { arrive = done; }); },
  onError: (m: string) => notices.push(m),
  onKeep: (d: { text: string }) => kept.push(d.text),
} as unknown as Parameters<typeof Composer>[0]);
said('first');
said('second');
await Bun.sleep(0);
arrive(true);
await Bun.sleep(0);
const spoken = { sent, kept: kept.at(-1), notices: notices.splice(0).length };

// Expanding a question changes the Send button, but the words still belong to
// the box they were written in. Opening a saved draft must preserve that too.
const { chatDraft, keepChatDraft, takeSavedDraft } = await import('../../src/store/chatDraft');
const draftTarget = { machine: 'mac', device: 'pair', terminal: 'pane', session: 'chat' };
const delivered: string[] = [];
const draw = (question?: string) => Composer({
  agent: 'Codex', draftTarget, question, running: false, canStop: false, offline: false,
  onStop: () => undefined, voiceOwner: () => null, onError: (why) => notices.push(why),
  onSend: async (text) => { delivered.push(text); return true; },
});
const submit = (question?: string) =>
  (find(draw(question), 'Pressable', question ? '提交答案' : '发送')!.props!.onPress as () => Promise<void>)();
const edit = (text: string, question?: string) =>
  (find(draw(question), 'TextInput')!.props!.onChangeText as (s: string) => void)(text);
edit('extra context');
await submit('one');
assert.deepEqual(delivered, [], 'ordinary chat must not become an answer');
assert.equal(chatDraft(draftTarget).text, 'extra context');
edit('my answer', 'one');
await submit('two');
await submit();
assert.equal(chatDraft(draftTarget).replyTo, 'one');
await submit('one');
keepChatDraft(draftTarget, (d) => takeSavedDraft({ ...d, saved: [{ text: 'old note', pictures: [] }] }));
await submit('two');
assert.equal(chatDraft(draftTarget).text, 'old note');
await submit();
assert.equal(notices.splice(0).length, 4);
assert.deepEqual(delivered, ['my answer', 'old note']);

// Re-render the same mounted box while its first photo is still uploading.
// A second tap of an old button is not a new draft. A newly typed line is.
const chatSlot = refIndex;
const photo = Promise.withResolvers<boolean>();
const tapped: string[] = [];
const button = () => {
  refIndex = chatSlot;
  const box = Composer({
    agent: 'Claude', draftTarget, running: true, canStop: true, offline: false,
    onStop: () => assert.fail('double tap stopped the turn'), voiceOwner: () => null,
    onSend: async (text) => {
      tapped.push(text);
      return text === 'photo' ? photo.promise : true;
    },
  });
  return find(box, 'Pressable', '发送')!.props!.onPress as () => Promise<void>;
};
keepChatDraft(draftTarget, () => ({ text: 'photo', pictures: [{ uri: '1.jpg', base64: 'AA' }] }));
const first = button();
const uploading = first();
void first();
keepChatDraft(draftTarget, () => ({ text: 'next', pictures: [] }));
void first();
const second = button();
const secondSend = second();
void second();
assert.deepEqual(tapped, ['photo', 'next']);
assert.equal(chatDraft(draftTarget).text, '');
await secondSend;
keepChatDraft(draftTarget, () => ({ text: 'still editing', pictures: [] }));
photo.resolve(false);
await uploading;
assert.equal(chatDraft(draftTarget).text, 'still editing');
assert.equal(chatDraft(draftTarget).saved?.[0].text, 'photo');

// Press the actual suggestion twice before the first send settles, without pressing Send.
const attempts: string[] = [];
let uses = 0;
let inBox = '';
const next = Promise.withResolvers<boolean>();
const suggestionChip = (text = '', pictures: { uri: string; base64: string }[] = []) => find(Composer({
  agent: 'Claude', running: false, canStop: false, offline: false, onStop: () => undefined, voiceOwner: () => null,
  suggestion: 'run tests', kept: { text, pictures },
  onUseSuggestion: () => { uses++; },
  onSend: (words) => { attempts.push(words); return next.promise; },
  onKeep: (draft) => { inBox = draft.text; },
}), 'Pressable', 'run tests')?.props;
const chip = suggestionChip();
const tap = chip?.onPress as () => Promise<void>;
const sending = tap();
tap();
const beforeReply = inBox;
next.resolve(false);
await sending;
const suggestion = {
  attempts, uses, beforeReply, retry: inBox, label: chip?.accessibilityLabel,
  withText: !!suggestionChip('unfinished'),
  withImage: !!suggestionChip('', [{ uri: 'draft.jpg', base64: 'AA==' }]),
};

const { LEGACY } = await import('../../src/ui/agentPick');
let choices: object | null = LEGACY;
mock.module('../../src/remote/useAgentChoices', () => ({ useAgentChoices: () => ({ choices, failed: false }) }));
const { getDraft, setDraft } = await import('../../src/store/draft');
const { default: NewTask } = await import('../../src/app/new');
setDraft({ machine: 'mac', device: 'pair', cwd: '/work' });
const box = find(NewTask(), Composer);
const start = box?.props?.onSend as (text: string, pictures: unknown[]) => Promise<boolean>;
const result = start('write the report', []);
await Bun.sleep(0);
for (const leave of cleanups) leave();
setDraft({ prompt: 'something else', cwd: '/other' });
fail(new Error('no such folder'));
const handled = await result;
const task = {
  handled, prompt: getDraft().prompt, failed: getDraft().failed?.map((f) => f.text),
  told: notices.some((n) => n.includes('no such folder')),
};
// Offered in the box again.
const offered = (find(NewTask(), Composer)?.props?.recovered as { text: string }[] | undefined)?.map((f) => f.text);

// A computer that says what it can start: its default, never the Agent picked for another one.
choices = null;
const page = () => find(NewTask(), Composer)?.props as Record<string, unknown>;
const send = async (pictures: unknown[] = []) => {
  const from = writes.length;
  cleanups.splice(0);
  const sending = (page().onSend as typeof start)('go', pictures);
  await Bun.sleep(0);
  fail(new Error('stop here'));
  return { ok: await sending, writes: writes.slice(from), told: notices.splice(0).join(' ') };
};
machine.ops = ['open', 'openimages', 'image', 'lastsession'];
notices.splice(0);
setDraft({ machine: 'mac', device: 'pair', cwd: '/work', agent: 'codex' });
const reading = { ...(await send()), name: page().agent };
const one = { installed: true, message: true, images: false, last: false, last_message: true };
choices = { default: 'gemini', agents: [{ ...one, id: 'codex', name: 'Codex', installed: false }, { ...one, id: 'gemini', name: 'Gemini CLI' }] };
const own = { name: page().agent, pictures: page().canAttach, last: !!page().onResume, words: await send(), picture: await send([{ uri: 'a', base64: '' }]) };
// The model picked goes with it; the computer's default goes unsaid, and so does one picked for another Agent.
const sol = { key: 'sol', label: 'Sol', detail: '', efforts: ['low'], older: false };
choices = { default: 'codex', agents: [{ ...one, id: 'codex', name: 'Codex', models: [sol, { ...sol, key: 'luna', label: 'Luna' }], default_model: 'sol' }] };
const tag = () => (page().level ? `${page().model} · ${page().level}` : page().model);
machine.ops = [...machine.ops, 'openmodel'];
const models: Record<string, unknown> = { unsaid: [tag(), (await send()).writes] };
setDraft({ model: 'luna', effort: 'low' });
models.picked = [tag(), (await send()).writes];
setDraft({ model: 'opus', effort: 'max' });
models.foreign = [tag(), (await send()).writes];
setDraft({ model: 'luna', effort: 'low', resume: { id: 's', title: '', updated: 0 } });
models.resumed = [tag() ?? null, (await send()).writes];
setDraft({ resume: undefined });
// A computer that lists no `openmodel` would drop it unsaid.
machine.ops = machine.ops.filter((o) => o !== 'openmodel');
models.older = [tag() ?? null, (await send()).writes];
setDraft({ model: undefined, effort: undefined });
choices = LEGACY;
const old = { name: page().agent, pictures: page().canAttach, last: !!page().onResume, words: await send() };
(page().onModel as () => void)();
const flipped = getDraft().agent;
console.log(JSON.stringify({ spoken, suggestion, task, offered, agents: { reading, own, old, flipped }, models }));
