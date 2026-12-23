// Run in its own process: what a tap on each thing in a reply does, as it is drawn.
import { mock } from 'bun:test';
import { type ReactNode, createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { rn } from '../rn';

const presses: { text: string; press: () => void }[] = [];
const words = (n: ReactNode): string => (Array.isArray(n) ? n.map(words).join('') : typeof n === 'string' ? n : n && typeof n === 'object' && 'props' in n ? words((n.props as { children?: ReactNode }).children) : '');
const did: unknown[] = [];
mock.module('react-native', () => rn({
  Linking: { openURL: async (url: string) => did.push(['open', url]) },
  Text: ({ children, onPress }: { children?: ReactNode; onPress?: () => void }) => {
    if (onPress) presses.push({ text: words(children), press: onPress });
    return createElement('span', null, children);
  },
  View: ({ children }: { children?: ReactNode }) => createElement('div', null, children),
  Pressable: 'button', ScrollView: 'div',
  StyleSheet: { create: (s: unknown) => s, hairlineWidth: 1 },
  useWindowDimensions: () => ({ width: 390 }),
}));
mock.module('expo-clipboard', () => ({ setStringAsync: async (text: string) => did.push(['copy', text]) }));
const { Markdown } = await import('../../src/ui/markdown');

const text = [
  '[web](https://fibo.page) [dev](http://localhost:3000/a) http://127.0.0.1:8080',
  '[page](out/page.html) [pdf](out/a.pdf) ![shot](out/shot.png) ![gone](out/a.psd)',
  '`src/a.ts:12` `bun test` [`docs/a.md`](https://fibo.page/a)',
].join('\n\n');
const run = (media: boolean) => {
  presses.length = 0;
  const all: unknown[] = [];
  const files = { media, open: (path: string, written: string) => did.push(['preview', path, written]) };
  renderToStaticMarkup(createElement(Markdown, { text, t: {} as never, color: '', files, onNote: (note: string) => did.push(['say', note]) }));
  for (const p of presses) {
    did.length = 0;
    p.press();
    all.push([p.text, ...did]);
  }
  return all;
};
console.log(JSON.stringify({ media: run(true), kept: run(false) }));
