// Isolated by spacechips.test.ts: drive the component's layout handlers, not a device.
import { mock } from 'bun:test';
import type { ReactElement } from 'react';
import { rn } from '../rn';

const commands: number[] = [];
const refs: { current: unknown }[] = [];
let slot = 0;
const React = await import('react');
mock.module('react', () => ({
  ...React,
  useRef: (initial: unknown) => {
    const index = slot++;
    if (!refs[index]) refs[index] = { current: initial ?? { scrollTo: ({ x }: { x: number }) => commands.push(x) } };
    return refs[index];
  },
  useCallback: (fn: unknown) => fn,
  useEffect: (run: () => void) => run(),
}));
mock.module('react-native', () => rn({
  ScrollView: 'row', Text: 'text', Pressable: 'button', StyleSheet: { create: (styles: unknown) => styles },
}));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}) }));
const { SpaceChips } = await import('../../src/ui/spacechips');

type Layout = { onLayout: (e: { nativeEvent: { layout: { x: number; width: number } } }) => void };
type Tap = { props: { onPress: () => void } };
type Row = Layout & {
  onScroll: (e: { nativeEvent: { contentOffset: { x: number } } }) => void;
  children: ReactElement<Layout>[];
};
const chips = [null, 'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H'].map((name) => ({ name, count: 1, acts: 0 }));
const layout = (x: number, width: number) => ({ nativeEvent: { layout: { x, width } } });
function render(filter: string | null = 'H') {
  slot = 0;
  const { props } = SpaceChips({ chips, filter, onPick: () => {} }) as ReactElement<Row>;
  return {
    resize: (width: number) => props.onLayout(layout(0, width)),
    place: (x = 930, width = 160, index = chips.length - 1) => props.children[index].props.onLayout(layout(x, width)),
    scroll: (x: number) => props.onScroll({ nativeEvent: { contentOffset: { x } } }),
  };
}
function run(test: (view: ReturnType<typeof render>) => void, filter: string | null = 'H') {
  refs.length = commands.length = 0;
  test(render(filter));
  return [...commands];
}
/** What each tap hands back, with `filter` the space shown. */
function taps(filter: string | null, ...names: (string | null)[]) {
  refs.length = slot = 0;
  const picked: (string | null)[] = [];
  const { props } = SpaceChips({ chips, filter, onPick: (space) => picked.push(space) }) as ReactElement<Row>;
  for (const name of names) (props.children[chips.findIndex((c) => c.name === name)] as unknown as Tap).props.onPress();
  return picked;
}
console.log(JSON.stringify({
  pick: taps(null, 'H', null),
  again: taps('H', 'H', 'A', null),
  letGo: run((v) => {
    v.resize(390); v.place(18, 80, 0); v.place(); v.scroll(718);
    const free = render(null);
    free.place(18, 80, 0); free.resize(360);
  }),
  chipFirst: run((v) => { v.place(); v.resize(390); }),
  rowFirst: run((v) => { v.resize(390); v.place(); }),
  zeroFirst: run((v) => { v.resize(0); v.place(); v.resize(390); }),
  shrink: run((v) => { v.resize(1200); v.place(); v.resize(390); }),
  drag: run((v) => { v.resize(390); v.place(); v.scroll(0); v.resize(390); v.place(); }),
  left: run((v) => { v.scroll(500); v.place(380); v.resize(390); }),
  all: run((v) => { v.scroll(500); v.place(18, 80, 0); v.resize(390); }, null),
  remount: run((v) => {
    v.resize(390); v.place(); v.scroll(718);
    slot = 0;
    SpaceChips({ chips: [], filter: null, onPick: () => {} });
    const fresh = render();
    fresh.place(); fresh.resize(390);
  }),
}));
