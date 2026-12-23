// The 「按住 说话」 bar, driven the way a finger does: the real useHold and haptic.ts, with a
// dictation that only notes what it is asked.
import { mock } from 'bun:test';
import { rn } from '../rn';

const React = await import('react');
mock.module('react', () => ({
  ...React,
  useEffect: () => undefined,
  useLayoutEffect: () => undefined,
  useState: (initial: unknown) => [initial, () => undefined],
  useRef: (value: unknown) => ({ current: value }),
  useCallback: (f: unknown) => f,
}));
mock.module('react-native', () => rn({ Platform: { OS: 'android' }, Animated: {}, Easing: {}, Text: 'Text', View: 'View', StyleSheet: { create: (s: unknown) => s } }));
mock.module('react-native-svg', () => ({ default: 'Svg', Defs: 'Defs', RadialGradient: 'RadialGradient', Rect: 'Rect', Stop: 'Stop' }));
mock.module('expo-router', () => ({ useFocusEffect: (run: () => unknown) => void run() }));
const ticks: string[] = [];
mock.module('expo-haptics', () => ({
  ImpactFeedbackStyle: { Medium: 'medium', Heavy: 'heavy' },
  // A browser has no motor: the press goes on all the same.
  impactAsync: async (style: string) => {
    ticks.push(style);
    throw new Error('Haptic.impactAsync is not available');
  },
}));

const { useHold, TOO_SHORT_MS } = await import('../../src/ui/holdtalk');

let now = 1000;
Date.now = () => now;
const asked: string[] = [];
const dictation = {
  can: true, listening: false, reading: false, heard: '', level: () => 0,
  begin: () => void asked.push('begin'),
  finish: async () => { asked.push('finish'); return ' 改一下标题 '; },
  cancel: () => void asked.push('cancel'),
};
let owner: object | null = {};
const said: string[] = [];
let nothing = 0;
const { handlers } = useHold(dictation, { owner: () => owner, said: (text) => said.push(text), nothing: () => nothing++ });
const at = (pageY: number) => ({ nativeEvent: { pageY } }) as Parameters<typeof handlers.onResponderGrant>[0];
/** What happened since the last look. */
function took() {
  const seen = { asked: asked.splice(0), ticks: ticks.splice(0), said: said.splice(0), nothing };
  nothing = 0;
  return seen;
}

// The finger lands: listening and the tick, in the same call, no timer between.
handlers.onResponderGrant(at(600));
const down = took();
// Let go at once: a tap. Nothing is read or sent, and it says to hold.
now += TOO_SHORT_MS - 1;
handlers.onResponderRelease();
await Bun.sleep(0);
const tap = took();

handlers.onResponderGrant(at(600));
now += TOO_SHORT_MS;
handlers.onResponderRelease();
await Bun.sleep(0);
const held = took();

handlers.onResponderGrant(at(600));
handlers.onResponderMove(at(600 - 81));
now += 2000;
handlers.onResponderRelease();
await Bun.sleep(0);
const away = took();

// A system dialog or gesture takes the touch.
handlers.onResponderGrant(at(600));
now += 2000;
handlers.onResponderTerminate();
await Bun.sleep(0);
const taken = took();

// The page has nothing to send to: no microphone, no tick.
owner = null;
handlers.onResponderGrant(at(600));
now += 2000;
handlers.onResponderRelease();
await Bun.sleep(0);
const nowhere = took();

console.log(JSON.stringify({ down, tap, held, away, taken, nowhere }));
