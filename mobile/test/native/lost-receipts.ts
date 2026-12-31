// The real new-task page and its request ids, with only the computer replaced: `answer` decides
// what each write hears back.
import { mock } from 'bun:test';
import { rn } from '../rn';
import type { Card, Machine, Other } from '../../src/remote/types';

const React = await import('react');
mock.module('react', () => ({
  ...React,
  useEffect: () => undefined,
  useLayoutEffect: () => undefined,
  useState: (initial: unknown) => [typeof initial === 'function' ? initial() : initial, () => undefined],
  useRef: (value: unknown) => ({ current: value }),
  useMemo: (make: () => unknown) => make(),
  useCallback: (f: unknown) => f,
  useSyncExternalStore: (_subscribe: unknown, get: () => unknown) => get(),
}));
mock.module('react-native', () => rn({ View: 'View', Text: 'Text', Pressable: 'Pressable', ScrollView: 'ScrollView', StyleSheet: { create: (s: unknown) => s } }));
let went: unknown;
let refreshing = '';
mock.module('expo-router', () => ({ router: { replace: (to: unknown) => { went = to; }, back: () => undefined, push: () => undefined }, useFocusEffect: (run: () => unknown) => run() }));
mock.module('../../src/actions', () => ({ confirm: async () => false, setSpaceQuiet: async () => undefined, oops: () => undefined }));
for (const [file, name] of [['composer', 'Composer'], ['startsheet', 'StartSheet'], ['icons', 'Icon'], ['keyboard', 'KeyboardSafe'], ['spacefield', 'SpaceField']]) {
  mock.module(`../../src/ui/${file}`, () => ({ [name]: name }));
}
mock.module('../../src/ui/kit', () => ({ mono: {}, Btn: 'Btn', Label: 'Label', Nav: 'Nav', Notice: 'Notice', Switch: 'Switch' }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}), ago: () => '' }));
mock.module('../../src/store/kv', () => ({ remembered: (_k: string, v: object) => ({ get: () => v, set: () => undefined, subscribe: () => () => undefined }) }));
mock.module('../../src/store/sentPictures', () => ({ rememberSent: () => undefined }));
const { UnknownWrite } = await import('../../src/remote/named');
const machine = { id: 'mac', status: 'online', link: { device: 'pair' }, ops: ['open', 'openimages', 'image'], cards: [], spaceList: [] as { id: string; name: string; cwd: string }[] };
let answer: () => unknown = () => { throw new UnknownWrite('lost'); };
let lastTerminal: string | null = 't';
const opened: { request: string; space?: string }[] = [];
let uploads = 0;
mock.module('../../src/remote/hub', () => ({
  useHub: () => ({ machines: [machine] }), getMachine: () => machine,
  remote: () => ({ request: async () => ({ session: { id: 'A', title: 'Last', updated: 1, terminal: lastTerminal } }) }),
  refresh: (_id: string, terminal: string) => { refreshing = terminal; return new Promise<void>(() => {}); },
  speaksV2: () => true, supports: (_m: unknown, op: string) => machine.ops.includes(op), transcribe: async () => '',
  write: async (_m: string, op: string, f: { request: string }) => {
    if (op === 'image') return { path: `/p/${++uploads}` };
    opened.push(f);
    return answer();
  },
}));
const luna = { key: 'luna', label: 'Luna', detail: '', efforts: ['low', 'high'], older: false };
const one = { installed: true, message: true, images: true, last: true, last_message: true };
mock.module('../../src/remote/useAgentChoices', () => ({
  useAgentChoices: () => ({ failed: false, choices: { default: 'claude', agents: [{ ...one, id: 'claude', name: 'Claude', models: [luna], default_model: 'other' }, { ...one, id: 'codex', name: 'Codex' }] } }),
}));

type Node = { type?: unknown; props?: Record<string, unknown> };
function find(node: unknown, type: unknown): Node | undefined {
  if (Array.isArray(node)) return node.map((n) => find(n, type)).find(Boolean);
  if (!node || typeof node !== 'object') return undefined;
  const n = node as Node;
  return n.type === type ? n : find(n.props?.children, type);
}
const { setDraft } = await import('../../src/store/draft');
const { default: NewTask } = await import('../../src/app/new');
const picture = [{ uri: 'file:///one', base64: 'aa' }];
const tap = async (words: string, draft: object = {}, pictures = picture) => {
  setDraft({ machine: 'mac', device: 'pair', cwd: '/work', agent: 'claude', ...draft });
  await (find(NewTask(), 'Composer')!.props!.onSend as (t: string, p: unknown[]) => Promise<boolean>)(words, pictures);
  return opened.at(-1)!.request;
};
// The first open creates its own space. The next list knows about it even if the receipt was lost.
await tap('first', {}, []);
machine.spaceList.push({ id: 'auto', name: 'Work', cwd: '/work' }, { id: 'other', name: 'Other', cwd: '' });
await tap('first', {}, []);
await tap('first', { space: 'other' }, []);
await tap('first', { space: undefined, cwd: '/work/sub' }, []);
await tap('edited', {}, []);
const firstSpace = opened.splice(0);
machine.spaceList.length = 0;
const ids = [await tap('fix it'), await tap('fix it')];
const after1 = uploads;
ids.push(await tap('fix it now'), await tap('fix it', { agent: 'codex' }));
answer = () => ({ terminal: 't' });
await tap('fix it');
ids.push(await tap('fix it'));
answer = () => { throw new UnknownWrite('lost'); };
const resume = { resume: { id: 'old', title: 'Old', updated: 1 } };
const resumed = [await tap('', resume, []), await tap('', resume, [])];
answer = () => { throw new Error('no such folder'); };
const refused = [await tap('again', { resume: undefined }), await tap('again', { resume: undefined })];
answer = () => { throw new UnknownWrite('lost'); };
machine.ops.push('openmodel');
const model = { model: 'luna', effort: 'low' };
const models = [await tap('think'), await tap('think', model), await tap('think', model), await tap('think', { ...model, effort: 'high' })];
const created = { refreshing, went };
// Pick the last conversation from the new-task page, first while running, then after it exited.
machine.ops.push('lastsession');
const pickLast = () => (find(NewTask(), 'Composer')!.props!.onResume as () => Promise<void>)();
await pickLast();
const running = went;
lastTerminal = null;
await pickLast();
answer = () => ({ terminal: 'r' });
await tap('', {}, []);
const reopened = went;

const { EndedPanel } = await import('../../src/ui/endedpanel');
const { keepChatDraft, chatDraft } = await import('../../src/store/chatDraft');
const draft = { machine: 'mac', device: 'pair', terminal: 'previous', session: 'old' };
keepChatDraft(draft, (d) => ({ ...d, text: 'unsent' }));
answer = () => ({ terminal: 'picked-up' });
const panel = (taken?: Card) => EndedPanel({
  m: machine as unknown as Machine, draft,
  target: { state: 'ended', terminal: draft.terminal, session: draft.session, held: null, other: { session: 'old', resumable: true } as Other, taken },
});
(find(panel(), 'Btn')!.props!.onPress as () => void)();
await Bun.sleep(0);
const pickedUp = { refreshing, went, text: chatDraft({ ...draft, terminal: 'picked-up' }).text };

// The terminal has changed conversations. Choosing it while the old one resumes wins.
const late = Promise.withResolvers<{ terminal: string }>();
answer = () => late.promise;
const other = { ...draft, session: 'other' };
keepChatDraft(draft, (d) => ({ ...d, text: 'old words' }));
keepChatDraft(other, (d) => ({ ...d, text: 'other words' }));
const [resumeOld, seeOther] = panel({ id: other.terminal, session: other.session } as Card)!.props.children as Node[];
(resumeOld.props!.onPress as () => void)();
(seeOther.props!.onPress as () => void)();
late.resolve({ terminal: 'resumed-elsewhere' });
await Bun.sleep(0);
const switched = { refreshing, went, old: chatDraft({ ...draft, terminal: 'resumed-elsewhere' }).text, other: chatDraft(other).text };
console.log(JSON.stringify({ ids, uploads: after1, resumed, refused, models, created, running, reopened, pickedUp, switched, firstSpace }));
