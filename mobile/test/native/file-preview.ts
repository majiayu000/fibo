// Keep one preview mounted while its terminal changes conversations and reconnects.
import { mock } from 'bun:test';
import type { ReactElement } from 'react';
import type { Machine } from '../../src/remote/types';
import { rn } from '../rn';

const React = await import('react');
let deps: unknown[] = [];
let cleanup: (() => void) | undefined;
const writes: unknown[] = [];
mock.module('react', () => ({
  ...React,
  useMemo: (get: () => unknown) => get(),
  useState: (initial: unknown) => [initial, (value: unknown) => writes.push(value)],
  useEffect: (run: () => (() => void) | undefined, next: unknown[]) => {
    if (next.every((value, i) => Object.is(value, deps[i]))) return;
    cleanup?.();
    deps = next;
    cleanup = run();
  },
}));
mock.module('react-native', () => rn({ ActivityIndicator: 'loading', ScrollView: 'scroll', Text: 'text', View: 'view' }));
mock.module('expo-clipboard', () => ({ setStringAsync: async () => true }));
let route: unknown;
mock.module('expo-router', () => ({
  router: { push: (to: { params: unknown }) => { route = to.params; } },
  useLocalSearchParams: () => route,
}));
const machine = { id: 'mac', status: 'online', cards: [{ id: 't', session: 'A' }] };
const reads: unknown[] = [];
let finish!: () => void;
mock.module('../../src/remote/hub', () => ({
  useHub: () => ({ machines: [machine] }), supports: () => true, NOT_YET: '',
  remote: () => ({
    request: (_op: string, fields: unknown) => {
      reads.push(fields);
      return new Promise((done) => { finish = () => done({ path: '/A/note.md', text: 'A', markdown: true }); });
    },
  }),
}));
mock.module('../../src/ui/kit', () => ({ Nav: 'nav', Notice: 'notice', Btn: 'button', mono: '', useBottom: () => 0 }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}) }));
mock.module('../../src/ui/toolview', () => ({ textRows: () => [] }));
mock.module('../../src/ui/picture', () => ({ PictureView: 'picture' }));
mock.module('../../src/ui/codeview', () => ({ CodeView: 'code' }));
mock.module('../../src/ui/markdown', () => ({ Markdown: 'markdown' }));
const { default: FileScreen } = await import('../../src/app/file');
const { useFiles } = await import('../../src/ui/useFiles');
function draw() {
  const screen = FileScreen();
  const detail = (screen.type as (p: unknown) => ReactElement<{ children: ReactElement<{ text?: string }>[] }>)(screen.props);
  return detail.props.children.find((node) => node.type === 'notice')?.props.text;
}
useFiles(machine as unknown as Machine, 't', 'A').open('note.md', 'code');
draw();
machine.cards[0].session = 'B';
const switched = draw();
finish();
await Bun.sleep(0);
machine.status = 'offline';
draw();
machine.status = 'online';
const reconnected = draw();
console.log(JSON.stringify({ route, reads, writes, switched, reconnected }));
