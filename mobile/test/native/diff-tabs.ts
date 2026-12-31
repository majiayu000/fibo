// Run in its own process: the 改动 page's two parts, over what each kind of computer answers.
import { mock } from 'bun:test';
import type { ReactElement } from 'react';
import { rn } from '../rn';

let cells: unknown[] = [];
let slot = 0;
const effect = (run: () => unknown, deps?: unknown[]) => {
  const i = slot++;
  const had = cells[i] as { deps?: unknown[]; end?: unknown } | undefined;
  if (had && deps && had.deps?.every((d, k) => Object.is(d, deps[k]))) return;
  if (typeof had?.end === 'function') had.end();
  cells[i] = { deps, end: run() };
};
const React = await import('react');
mock.module('react', () => ({
  ...React,
  useCallback: (fn: unknown) => fn,
  useMemo: (fn: () => unknown) => fn(),
  useLayoutEffect: effect,
  useEffect: effect,
  useState: (initial: unknown) => {
    const i = slot++;
    if (!(i in cells)) cells[i] = initial;
    return [cells[i], (value: unknown) => { cells[i] = typeof value === 'function' ? value(cells[i]) : value; }];
  },
  useRef: (initial: unknown) => {
    const i = slot++;
    return (cells[i] ??= { current: initial });
  },
}));
mock.module('react-native', () => rn({
  ActivityIndicator: 'spinner', Pressable: 'press', ScrollView: 'scroll', Text: 'text',
  View: 'view', FlatList: 'files', StyleSheet: { create: (s: unknown) => s },
}));
let route: Record<string, string> = {};
mock.module('expo-router', () => ({ useIsFocused: () => true, useLocalSearchParams: () => route }));
let ops: string[] = [];
const machine = { id: 'm', link: { device: 'D1' }, status: 'online', cards: [{ id: 't', session: 's', phase: 'idle' }] };
mock.module('../../src/remote/selectors', () => ({
  useHubSelector: (select: (state: unknown) => unknown) => select({ machines: [machine] }),
  shallowEqual: () => false,
}));
type Answer = Record<string, unknown> | string;
let tree: Answer = {};
let turn: Answer = {};
let asked: unknown[] = [];
mock.module('../../src/remote/hub', () => ({
  supports: (_: unknown, op: string) => ops.includes(op),
  getMachine: () => machine,
  NOT_YET: '',
  remote: () => ({
    request: async (_: string, fields: { turn?: boolean }) => {
      asked.push(fields);
      const answer = fields.turn ? turn : tree;
      if (typeof answer === 'string') throw Error(answer);
      return answer;
    },
  }),
}));
mock.module('../../src/store/reviewed', () => ({ useReviewed: () => ({ has: () => false, toggle: () => {} }) }));
mock.module('../../src/actions', () => ({ oops: () => {} }));
mock.module('../../src/remote/sendMessage', () => ({ sendToConversation: async () => {} }));
mock.module('../../src/ui/kit', () => ({ Btn: 'btn', Nav: 'nav', Notice: 'notice', useBottom: () => 0, TITLE_WEIGHT: '600', mono: 'mono' }));
mock.module('../../src/ui/parttabs', () => ({ PartTabs: 'tabs' }));
mock.module('../../src/ui/icons', () => ({ Icon: 'icon' }));
mock.module('../../src/ui/sheets', () => ({ SayDialog: 'dialog' }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}), clock: (at: number) => `at ${at}` }));
mock.module('../../src/ui/status', () => ({ tilde: (s: string) => s }));
const { default: DiffScreen } = await import('../../src/app/diff');

type Props = { children?: unknown; label?: string; title?: string; text?: string; on?: string; onPick?: (part: string) => void; data?: { path: string }[]; ListHeaderComponent?: ReactElement<Props>; ListEmptyComponent?: ReactElement<Props> };
function draw() {
  slot = 0;
  const seen = { title: '', part: '', notices: [] as string[], files: [] as string[], note: '', buttons: [] as string[] };
  let pick: ((part: string) => void) | undefined;
  const see = (node: unknown): void => {
    if (Array.isArray(node)) return node.forEach(see);
    if (!node || typeof node !== 'object' || !('props' in node)) return;
    const { type, props } = node as ReactElement<Props>;
    if (type === 'nav') seen.title = props.title ?? '';
    if (type === 'tabs') { seen.part = props.on ?? ''; pick = props.onPick; }
    if (type === 'notice') seen.notices.push(props.text ?? '');
    if (type === 'btn') seen.buttons.push(props.label ?? '');
    if (type === 'files') {
      seen.files = (props.data ?? []).map((f) => f.path);
      seen.note = String(props.ListHeaderComponent?.props.children ?? '');
      if (!props.data?.length) seen.notices.push(props.ListEmptyComponent?.props.text ?? '');
    }
    see(props.children);
  };
  const screen = DiffScreen();
  see((screen.type as (p: unknown) => unknown)(screen.props));
  return { seen, pick };
}
async function open(params: Record<string, string>, then?: string) {
  cells = [];
  asked = [];
  route = { machine: 'm', terminal: 't', ...params };
  draw();
  await new Promise((done) => setTimeout(done, 0));
  if (then) {
    draw().pick?.(then);
    draw();
    await new Promise((done) => setTimeout(done, 0));
  }
  return { ...draw().seen, asked };
}
const of = (path: string, more = {}) => ({ cwd: '/w', added: 1, removed: 0, files: path ? [{ path, added: 1, removed: 0, status: 'M', patch: '' }] : [], ...more });
const NEW = ['diff', 'send', 'turndiff'];
const OLD = ['diff', 'send'];
const LINE = { turn: '1', session: 's', at: '100' };

const out: Record<string, unknown> = {};
ops = NEW;
[tree, turn] = [of('uncommitted.ts'), of('this-turn.ts', { turn_began: 100 })];
out.fromLine = await open(LINE);
out.fromOlderLine = await open({ ...LINE, at: '50' });
out.fromHeader = await open({});
out.picked = await open({}, 'turn');
tree = of('');
out.committed = await open({});
out.committedPicked = await open({}, 'tree');
tree = '这里不是 git 仓库';
out.noGit = await open({});
ops = OLD;
tree = of('uncommitted.ts');
out.oldHost = await open(LINE);
ops = ['diff'];
tree = of('names.ts', { summary: true });
out.lesser = await open(LINE);
console.log(JSON.stringify(out));
