// The real component, with only what it reaches outside itself replaced.
import '../lang';
import { mock } from 'bun:test';
import { rn } from '../rn';

let open = false;
const React = await import('react');
mock.module('react', () => ({ ...React, useEffect: () => {}, useState: (v: unknown) => [typeof v === 'function' ? (v as () => unknown)() : v === false ? open : v, () => {}] }));
mock.module('react-native', () => rn({ Text: 'Text', View: 'View', Pressable: 'Pressable', StyleSheet: { create: (x: unknown) => x } }));
const copied: string[] = [];
mock.module('expo-clipboard', () => ({ setStringAsync: async (text: string) => { copied.push(text); return true; } }));
mock.module('../../src/ui/kit', () => ({ mono: 'mono' }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}) }));
mock.module('../../src/ui/now', () => ({ useNow: () => 100 }));
const { ChatFactsView } = await import('../../src/ui/chatfacts');

type Node = { type?: unknown; props?: Record<string, unknown> };
const nodes: Node[] = [];
function walk(n: unknown): string[] {
  if (Array.isArray(n)) return n.flatMap(walk);
  if (typeof n === 'string') return n ? [n] : [];
  if (!n || typeof n !== 'object') return [];
  const node = n as Node;
  if (typeof node.type === 'function') return walk((node.type as (p: unknown) => unknown)(node.props));
  nodes.push(node);
  return walk(node.props?.children);
}
const facts = {
  error: 'boom', line: '后台留着 1 个服务',
  subagents: { line: '子代理 1 在跑 · 1 中断 · 1 完成', live: true, list: [
    { id: '1', name: 'reader', started: 40, ended: null, stopped: false },
    { id: '2', name: 'cut', started: 5, ended: 8, stopped: true },
    { id: '3', name: 'done', started: 5, ended: 7, stopped: false },
  ] },
};
const draw = () => walk(React.createElement(ChatFactsView, { facts } as never));
const folded = draw();
const selectable = nodes.some((n) => n.props?.children === 'boom' && n.props.selectable);
(nodes.find((n) => n.props?.accessibilityLabel === '复制错误')!.props!.onPress as () => void)();
await Bun.sleep(0);
open = true;
const opened = draw();
console.log(JSON.stringify({ folded, selectable, copied, opened: opened.slice(opened.indexOf('·')) }));
process.exit(0);
