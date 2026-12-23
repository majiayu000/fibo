// The line where a turn was stopped and the fold above an answer, drawn with and without calls to
// open.
import { mock } from 'bun:test';
import { rn } from '../rn';

const pressed: { props: Record<string, unknown> }[] = [];
const { createElement } = await import('react');
const { renderToStaticMarkup } = await import('react-dom/server');
type P = Record<string, unknown> & { children?: never };
mock.module('react-native', () => rn({
  ActivityIndicator: () => null, Image: () => null, StyleSheet: { create: (s: unknown) => s, hairlineWidth: 1 },
  Text: ({ children }: P) => createElement('span', null, children),
  View: ({ children }: P) => createElement('div', null, children),
  Pressable: (props: P) => { pressed.push({ props }); return createElement('div', null, typeof props.children === 'function' ? null : props.children); },
}));
mock.module('expo-clipboard', () => ({ setStringAsync: async () => undefined }));
mock.module('../../src/ui/icons', () => ({ Icon: () => null }));
mock.module('../../src/ui/kit', () => ({ mono: {} }));
mock.module('../../src/ui/markdown', () => ({ Markdown: () => null }));
mock.module('../../src/ui/sheets', () => ({ SelectSheet: () => null }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}), clock: () => '18:20', ago: () => '' }));
const { setLanguage } = await import('../../src/i18n');
setLanguage('zh');
const { StopLine } = await import('../../src/ui/stopLine');
const { Theirs } = await import('../../src/ui/message');

const opened: number[] = [];
function draw(node: unknown) {
  pressed.length = 0;
  const words = renderToStaticMarkup(node as never).replace(/<[^>]*>/g, '');
  const button = pressed.find((p) => p.props.accessibilityRole === 'button' && p.props.onPress && !p.props.disabled);
  (button?.props.onPress as undefined | (() => void))?.();
  return { words, button: !!button };
}
const onTools = (seq: number) => { opened.push(seq); };
const stop = (tools: object) => ({ seq: 7, at: 1, role: 'stop' as const, text: '停下了', tools });
const answer = { seq: 3, at: 1, role: 'agent' as const, text: 'ok', tools: { commands: 2, calls: 2 } };
console.log(JSON.stringify({
  worked: draw(createElement(StopLine, { m: stop({ commands: 2, calls: 2, took: 40 }), onTools })),
  bare: draw(createElement(StopLine, { m: stop({}), onTools })),
  unreadable: draw(createElement(StopLine, { m: stop({ commands: 2, calls: 2 }) })),
  answer: draw(createElement(Theirs, { m: answer, agent: 'claude', onTools })).button,
  unlisted: draw(createElement(Theirs, { m: answer, agent: 'grok' })).button,
  opened,
}));
