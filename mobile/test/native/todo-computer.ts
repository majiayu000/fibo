// Inspect the real rows and detail in a separate process so native mocks stay local.
import { mock } from 'bun:test';
import type { ReactElement } from 'react';
import { rn } from '../rn';

const paired = [' Mini ', 'Studio'].map((name, i) => ({
  id: 'host-' + i, name, link: { device: 'pair-' + i }, status: i ? 'offline' : 'online',
  spaces: { p: 'Project' },
  todos: [{ id: 'task', title: 'Fix CI', agent: 'claude', space: 'p' }],
  cards: [{ id: 'chat', title: 'Fix CI', agent: 'claude', space: 'p', column: 'stale' }],
}));
let machines = paired;
let expanded = false;
let machine = '';
const React = await import('react');
mock.module('react', () => ({
  ...React,
  useState: (initial: unknown) => [initial === false ? expanded : initial, () => {}],
  useRef: (current: unknown) => ({ current }),
  useCallback: (fn: unknown) => fn,
  useEffect: () => {},
}));
mock.module('react-native', () => rn({
  Pressable: 'button', ScrollView: 'scroll', Text: 'text', View: 'view',
  StyleSheet: { create: (styles: unknown) => styles },
}));
mock.module('expo-router', () => ({
  router: { push: (route: unknown) => route },
  useLocalSearchParams: () => ({ machine, id: 'task' }),
  useFocusEffect: () => {},
}));
mock.module('../../src/remote/hub', () => ({
  useHub: () => ({ machines }), supports: () => false, getMachine: () => undefined,
  refresh: () => {}, write: () => { throw Error('unexpected write'); },
}));
mock.module('../../src/remote/selectors', () => ({ useHubSelector: () => machines }));
mock.module('../../src/actions', () => ({ oops: () => {} }));
mock.module('../../src/i18n', () => ({ tk: (s: string) => s, tr: (s: string) => s, hostWords: (s: string) => s }));
mock.module('../../src/ui/kit', () => ({
  Group: 'group', Nav: 'nav', Notice: 'notice', Round: 'round', Wide: 'wide', useBottom: () => 0,
}));
mock.module('../../src/ui/tabs', () => ({ TabBar: 'tabs' }));
mock.module('../../src/ui/icons', () => ({ SpaceDot: 'dot' }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}), ago: () => '' }));
mock.module('../../src/ui/agentsheet', () => ({ AgentSheet: 'sheet' }));
mock.module('../../src/remote/useAgentChoices', () => ({ useAgentChoices: () => ({ failed: false }) }));
mock.module('../../src/ui/todoWord', () => ({ StateWord: 'state', DueWord: 'due' }));
const { default: Todos } = await import('../../src/app/todos');
const { default: TodoScreen } = await import('../../src/app/todo');

type Props = { children?: unknown; onPress: () => { pathname: string; params: { machine: string } } };
function inspect() {
  const rows: string[][] = [];
  const labels = (words: string[]) => words.filter(w => /Mini|Studio|host-|^\s+$/.test(w));
  function read(node: unknown): string[] {
    if (Array.isArray(node)) return node.flatMap(read);
    if (typeof node === 'string') return [node];
    if (!node || typeof node !== 'object' || !('props' in node)) return [];
    const { type, props } = node as ReactElement<Props>;
    if (typeof type === 'function') return read((type as (p: Props) => unknown)(props));
    const words = read(props.children);
    if (type === 'button') {
      const { pathname, params } = props.onPress();
      rows.push([pathname, params.machine, ...labels(words)]);
    }
    return words;
  }
  expanded = true;
  read(Todos());
  expanded = false;
  const details = machines.map(m => {
    machine = m.id;
    return labels(read(TodoScreen()));
  });
  return { rows, details };
}

const both = inspect();
machines = paired.slice(0, 1);
const single = inspect();
machines = paired.map(m => ({ ...m, name: '  ' }));
const blank = inspect();
console.log(JSON.stringify({ both, single, blank }));
