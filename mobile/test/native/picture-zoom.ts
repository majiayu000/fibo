// Keep the preview mounted through layout and both taps, isolated from other tests' React mocks.
import { mock } from 'bun:test';
import type { ReactElement } from 'react';
import { rn } from '../rn';

const React = await import('react');
const cells: unknown[] = [];
let slot = 0;
mock.module('react', () => ({
  ...React,
  useState: (initial: unknown) => {
    const i = slot++;
    if (!(i in cells)) cells[i] = initial;
    return [cells[i], (value: unknown) => { cells[i] = typeof value === 'function' ? value(cells[i]) : value; }];
  },
}));
mock.module('react-native', () => rn({
  Image: 'image', Pressable: 'press', ScrollView: 'scroll', View: 'view', StyleSheet: { create: (styles: unknown) => styles },
}));
mock.module('../../src/ui/kit', () => ({ Notice: 'notice' }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}) }));
mock.module('../../src/i18n', () => ({ tr: String }));
const { PictureView } = await import('../../src/ui/picture');

type Node = ReactElement<{
  children: Node; onLayout: (event: unknown) => void; onPress: () => void;
  horizontal?: boolean; scrollEnabled?: boolean; style: unknown[]; source: { uri: string }; resizeMode: string;
}>;
function draw() {
  slot = 0;
  return PictureView({ uri: 'test.png', name: 'test' }) as Node;
}
draw().props.onLayout({ nativeEvent: { layout: { width: 320, height: 480 } } });
function preview() {
  let node = draw().props.children;
  const axes = [];
  while (node.type === 'scroll') {
    axes.push(node.props.scrollEnabled === false ? 'disabled' : node.props.horizontal ? 'x' : 'y');
    node = node.props.children;
  }
  const image = node.props.children.props;
  return { tap: node.props.onPress, state: { axes, size: image.style[0], uri: image.source.uri, mode: image.resizeMode } };
}
const fitted = preview();
fitted.tap();
const enlarged = preview();
enlarged.tap();
console.log(JSON.stringify([fitted.state, enlarged.state, preview().state]));
