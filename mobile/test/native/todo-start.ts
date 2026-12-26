// The real todo page: what its button says and does with and without an open conversation.
import { mock } from 'bun:test';
import { rn } from '../rn';

const React = await import('react');
const { setLanguage } = await import('../../src/i18n');
setLanguage('zh');
let choosing = false;
let states = 0;
mock.module('react', () => ({
  ...React,
  // The page's three states in order: the undo, busy, and whether the Agents are being chosen.
  useState: (initial: unknown) => (++states % 3 === 0 ? [choosing, (to: boolean) => { choosing = to; }] : [initial, () => undefined]),
  useRef: (current: unknown) => ({ current }),
  useCallback: (fn: unknown) => fn,
  useEffect: () => undefined,
}));
mock.module('react-native', () => rn({ ScrollView: 'scroll', Text: 'text', View: 'view', StyleSheet: { create: (s: unknown) => s } }));
let to = '';
let success = false;
let refreshing = '';
mock.module('expo-router', () => ({
  router: { push: (r: { pathname: string }) => { to = r.pathname; } },
  useLocalSearchParams: () => ({ machine: 'mac', id: 'one' }), useFocusEffect: (run: () => unknown) => run(),
}));
const machine = { id: 'mac', name: 'Mini', link: { device: 'pair' }, status: 'online', ops: ['open', 'todoadd', 'agents'], spaces: {}, todos: [{}] };
const { UnknownWrite } = await import('../../src/remote/named');
type Sent = { task: string; agent?: string; request?: string };
let sent: Sent[] = [];
mock.module('../../src/remote/hub', () => ({
  useHub: () => ({ machines: [machine] }), getMachine: () => machine, refresh: (_id: string, terminal: string) => {
    refreshing = terminal;
    return new Promise<void>(() => {});
  },
  supports: (_m: unknown, op: string) => machine.ops.includes(op),
  write: async (_m: string, _op: string, f: Sent) => { sent.push(f); if (success) return { terminal: 'fresh' }; throw new UnknownWrite('lost'); },
}));
mock.module('../../src/actions', () => ({ oops: () => undefined }));
mock.module('../../src/ui/kit', () => ({ Nav: 'nav', Notice: 'notice', Wide: 'wide', useBottom: () => 0 }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}), ago: () => '' }));
mock.module('../../src/ui/todoWord', () => ({ StateWord: 'state', DueWord: 'due' }));
mock.module('../../src/ui/agentsheet', () => ({ AgentSheet: 'sheet' }));
const one = { installed: true, message: true, images: true, last: true, last_message: true };
let read: unknown = { failed: false, choices: { default: 'claude', agents: [{ ...one, id: 'codex', name: 'Codex' }, { ...one, id: 'claude', name: 'Claude' }] } };
mock.module('../../src/remote/useAgentChoices', () => ({ useAgentChoices: () => read }));
const { default: TodoScreen } = await import('../../src/app/todo');

type Node = { type?: unknown; props?: Record<string, unknown> };
function find(node: unknown, type: unknown): Node | undefined {
  if (Array.isArray(node)) return node.map((n) => find(n, type)).find(Boolean);
  if (!node || typeof node !== 'object') return undefined;
  const n = node as Node;
  if (n.type === type) return n;
  if (typeof n.type === 'function') return find((n.type as (p: unknown) => unknown)(n.props), type);
  return find(n.props?.children, type);
}
const draw = (type: string) => { states = 0; return find(TodoScreen(), type)?.props as Record<string, never> | undefined; };
const plain = () => sent.map(({ task, agent }) => ({ task, ...(agent ? { agent } : {}) }));
async function tap(terminal?: string) {
  sent = [];
  choosing = false;
  machine.todos = [{ id: 'one', title: 'Fix CI', agent: 'codex', agent_name: 'Codex', space: 'p', terminal }];
  const button = draw('wide')!;
  (button.onPress as () => void)();
  await Bun.sleep(0);
  return button.label as string;
}
const going = { label: await tap('t'), to, opened: plain() };
const label = await tap();
const sheet = draw('sheet')! as unknown as { picked: string; choices: { agents: { id: string }[] }; onPick: (id: string) => void };
const choose = { label, sheet: { picked: sheet.picked, agents: sheet.choices.agents.map((a) => a.id) }, opened: plain() };
for (const id of ['claude', 'claude', 'codex']) { sheet.onPick(id); await Bun.sleep(0); }
const started = { opened: plain(), same: !!sent[0].request && sent[0].request === sent[1].request, another: sent[2].request !== sent[0].request };
machine.ops = ['open', 'todoadd'];
const older = { label: await tap(), opened: plain() };
machine.ops = ['open', 'todoadd', 'agents'];
read = { failed: true, choices: { default: 'claude', agents: [] } };
const unread = { label: await tap(), opened: plain() };
success = true;
to = '';
await tap();
console.log(JSON.stringify({ going, choose, started, older, unread, whileRefreshing: { to, refreshing } }));
