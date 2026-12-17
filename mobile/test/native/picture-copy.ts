// Isolate these view mocks from the rest of the Bun suite, as in unsent-line.ts.
import { mock } from 'bun:test';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import type { PressableProps } from 'react-native';
import { rn } from '../rn';

const presses: PressableProps[] = [];
mock.module('react-native', () => rn({
  ActivityIndicator: 'span', Image: 'img', Text: () => null, View: 'div',
  StyleSheet: { create: (styles: unknown) => styles },
  Pressable: (props: PressableProps) => { presses.push(props); return null; },
}));
mock.module('expo-clipboard', () => ({ setStringAsync: async () => true }));
mock.module('../../src/ui/icons', () => ({ Icon: () => null }));
mock.module('../../src/ui/kit', () => ({ mono: 'monospace' }));
mock.module('../../src/ui/markdown', () => ({ Markdown: () => null }));
mock.module('../../src/ui/md/parse', () => ({ readable: String }));
mock.module('../../src/ui/parse', () => ({ span: String }));
mock.module('../../src/ui/sheets', () => ({ SelectSheet: () => null }));
mock.module('../../src/ui/theme', () => ({ clock: String, useTheme: () => ({}) }));
mock.module('../../src/i18n', () => ({ tk: String, tr: String }));

const { Mine } = await import('../../src/ui/message');
const pictures = ['synthetic.jpg'];
const onPress = () => {};
for (const props of [
  { text: '', pictures, copyable: true },
  { text: 'caption', pictures, copyable: true },
  { text: '[1 张图片]', copyable: true },
  { text: '', onPress },
  { text: 'send now', onPress },
  { text: 'pending', pictures },
]) {
  renderToStaticMarkup(createElement(Mine, props));
}
console.log(JSON.stringify(presses.map((p) => [!!p.disabled, !!p.onPress, !!p.onLongPress])));
