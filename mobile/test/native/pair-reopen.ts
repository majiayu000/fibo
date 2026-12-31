// Reuse the mounted page as Expo Router does for another tap on the same link.
import { mock } from 'bun:test';
import { rn } from '../rn';

const cells: unknown[] = [];
let slot = 0;
let previous: unknown[] = [];
const React = await import('react');
mock.module('react', () => ({
  ...React,
  useState: (initial: unknown) => {
    const i = slot++;
    if (!(i in cells)) cells[i] = initial;
    return [cells[i], (value: unknown) => { cells[i] = value; }];
  },
  useRef: (initial: unknown) => cells[slot++] ??= { current: initial },
  useCallback: (fn: unknown) => fn,
  useEffect: (run: () => void, deps: unknown[]) => {
    if (deps.some((value, i) => value !== previous[i])) run();
    previous = deps;
  },
}));
mock.module('react-native', () => rn({
  Pressable: 'press', ScrollView: 'scroll', Text: 'text', TextInput: 'input', View: 'view',
  StyleSheet: { create: (styles: unknown) => styles },
}));
const external = { code: 'sample', key: 'sample' };
let params: Partial<typeof external> = {};
mock.module('expo-router', () => ({
  router: {},
  useNavigation: () => ({ replaceParams: (next: typeof params | undefined) => { params = next ?? {}; } }),
  useLocalSearchParams: () => params, useFocusEffect: () => {},
}));
mock.module('expo-camera', () => ({ CameraView: 'camera', useCameraPermissions: () => [null] }));
mock.module('../../src/ui/kit', () => ({ Nav: 'nav', Wide: 'wide', TITLE_WEIGHT: '700', useBottom: () => 0 }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}) }));
mock.module('../../src/push/provider', () => ({ usePush: () => ({}) }));
mock.module('../../src/remote/hub', () => ({ pair: () => { throw new Error('unexpected pairing'); } }));
mock.module('../../src/remote/link', () => ({ escape: encodeURIComponent, parseLink: (text: string) => {
  if (text.includes('invalid-code')) throw new Error('invalid link');
  return { relay: 'https://relay.invalid' };
} }));
mock.module('../../src/remote/close', () => ({ whatFailed: () => ({}) }));
const { default: Pair } = await import('../../src/app/pair');
type Node = { type: string; props: { value?: string; children?: Node[]; onPress: () => void; onChangeText: (text: string) => void } };
function draw() {
  slot = 0;
  const nodes: Node[] = [];
  function walk(child: Node | Node[] | undefined) {
    if (Array.isArray(child)) child.forEach(walk);
    else if (child && typeof child === 'object') { nodes.push(child); walk(child.props.children); }
  }
  walk(Pair() as unknown as Node);
  const buttons = nodes.filter(node => node.type === 'wide');
  return { button: buttons.at(-1)!.props, confirming: buttons.length === 2, input: nodes.find(node => node.type === 'input')?.props };
}
function open() {
  params = external;
  draw();
  return draw();
}
draw().input!.onChangeText('fixture-paste');
const first = open();
first.button.onPress();
const cancelled = draw();
const again = open();
if (again.confirming) again.button.onPress();
draw();
params = { ...external, code: 'invalid-code' };
draw();
const invalid = draw();
invalid.input!.onChangeText('new-paste');
draw().button.onPress();
const pasted = draw();
pasted.button.onPress();
const final = draw();
console.log(JSON.stringify({
  first: first.confirming, cancelled: cancelled.confirming, preserved: cancelled.input?.value, again: again.confirming,
  invalid: invalid.confirming, pasted: pasted.confirming, afterPaste: final.confirming, value: final.input?.value,
}));
