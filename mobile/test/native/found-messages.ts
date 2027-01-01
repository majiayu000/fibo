// The real section, drawn once per state, with only what it reaches outside itself replaced.
import { mock } from 'bun:test';
import assert from 'node:assert/strict';
import { rn } from '../rn';
import '../lang';

mock.module('react-native', () => rn({ Text: 'Text', View: 'View', Pressable: 'Pressable', ActivityIndicator: 'ActivityIndicator', StyleSheet: { create: (s: unknown) => s } }));
const opened: unknown[] = [];
mock.module('expo-router', () => ({ router: { push: (to: { params: unknown }) => opened.push(to.params) } }));
mock.module('../../src/ui/kit', () => ({ Btn: 'Btn', TITLE_WEIGHT: '400' }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}), ago: () => '刚刚' }));
mock.module('../../src/remote/hub', () => ({
  NOT_YET: '这台电脑的 Fibo 还不支持，更新后可用',
  supports: (m: { status: string; ops: string[] }, op: string) => m.status === 'online' && m.ops.includes(op),
}));
const { FoundMessages } = await import('../../src/ui/foundMessages');

type Node = { type?: unknown; props?: Record<string, unknown> };
const all = (n: unknown): Node[] => Array.isArray(n) ? n.flatMap(all) : n && typeof n === 'object' ? [n as Node, ...all((n as Node).props?.children)] : [];
const hit = (session: string, more = {}) => ({ session, title: session, space: 's', cwd: '/x', agent: 'claude', agent_name: 'Claude Code', at: 1, role: 'agent', text: 'Café 手机', ...more });
const place = (more: object) => ({ status: 'done', hits: [], next: null, error: '', ...more });
const draw = (p: unknown, m: object = {}, named = false, space: string | null = null) => all(FoundMessages({
  m: { id: 'mac', name: 'Mac', status: 'online', ops: ['search'], cards: [{ id: 't1', session: 'one' }], spaces: { s: 'fibo' }, ...m },
  place: p, query: 'Café 手机', space, named, onMore: () => undefined,
} as never));
const words = (nodes: Node[]) => nodes.flatMap((n) =>
  n.type === 'Btn' ? [`[${n.props!.label as string}]`] : n.type === 'Text' && typeof n.props?.children === 'string' ? [n.props.children] : []);

const shown = draw(place({ hits: [
  hit('one', { terminal: 't1', text: '🙂 Cafe\u0301 手机', highlights: [[3, 11]] }),
  hit('s2', { terminal: 'gone', title: 'two' }),
] }));
const rows = shown.filter((n) => typeof n.type === 'function').map((n) => (n.type as (p: unknown) => Node)(n.props));
// With or without offsets, show each passage in its original spelling.
const bold = (r: Node) => words(all(r).filter((n) => (n.props?.style as { fontWeight?: string })?.fontWeight === '600'));
assert.deepEqual(rows.map(bold), [['Cafe\u0301 手机'], ['Café 手机']]);
for (const r of rows) (r.props!.onPress as () => void)();
console.log(JSON.stringify({
  asked: words(draw(undefined)),
  nothing: words(draw(place({}))),
  away: words(draw(undefined, { status: 'offline' }, true)),
  dialing: words(draw(undefined, { status: 'connecting' })),
  old: words(draw(undefined, { ops: ['chat'] })),
  failed: words(draw(place({ status: 'failed', error: '忙' }))),
  narrowed: words(draw(place({ hits: [hit('one')], next: 'p2' }), {}, false, 'other')),
  hits: rows.map((r) => all(r).map((n) => n.props?.children).find((c) => c === 'one' || c === 'two')),
  opened,
}));
