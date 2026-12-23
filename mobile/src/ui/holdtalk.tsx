// Hold to talk, as Doubao does it (user, 2026-11-28: 「学习一下豆包的那个输入的设计」, 「松手，直接发送」):
// hold the 「按住 说话」 bar and a glow rises from the bottom of the screen, with what is heard so far and a
// wave that follows the voice; slide up and it turns red to drop it; let go to hand the words over.
// The microphone goes on the moment the finger lands, with a tick (haptic.ts): the bar does nothing
// else, so there is no tap to wait out, and the 220 ms once spent telling a tap from a hold (when the
// empty text box was what one held) cost the first syllable (user, 2026-12-23: 「按下立刻开始录」).
// Unlike Doubao the words show while talking: an Agent acts on them, so a misheard one is better
// seen before letting go (and the user asked for words as they talk: 「绿的时候，说话是直接出字的」).
import { useFocusEffect } from 'expo-router';
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Animated, Easing, type GestureResponderEvent, type StyleProp, StyleSheet, Text, View, type ViewStyle } from 'react-native';
import Svg, { Defs, RadialGradient, Rect, Stop } from 'react-native-svg';
import type { Dictation } from './dictation';
import { tick } from './haptic';
import { tr } from '../i18n';

/** Let go sooner than anyone says a word: nothing is read or sent, only said to hold. */
export const TOO_SHORT_MS = 300;
/** The finger this far above where it went down drops what was said. */
const AWAY_PX = 80;
/** The glow and the wave read the loudness this often. */
const TICK_MS = 90;
const BARS = 40;
export const GLOW_HEIGHT = 380;

export type Hold = {
  /** The glow is up: held, or the last words on their way back. */
  shown: boolean;
  away: boolean;
  /** Spread on the view that is held. */
  handlers: {
    onStartShouldSetResponder: () => boolean;
    onResponderTerminationRequest: () => boolean;
    onResponderGrant: (e: GestureResponderEvent) => void;
    onResponderMove: (e: GestureResponderEvent) => void;
    onResponderRelease: () => void;
    onResponderTerminate: () => void;
  };
};

type Press = { owner: object; focus: object };

export function useHold(d: Dictation, on: { owner: () => object | null; said: (text: string) => void; nothing?: () => void }): Hold {
  const [holding, setHolding] = useState(false);
  const [away, setAway] = useState(false);
  const y0 = useRef(0);
  const downAt = useRef(0);
  // The finger is down.
  const held = useRef(false);
  const awayNow = useRef(false);
  const focus = useRef<object | null>(null);
  const press = useRef<Press | null>(null);
  const latest = useRef({ on, d });
  latest.current = { on, d };

  const cancel = useCallback(() => {
    if (!press.current) return;
    press.current = null;
    held.current = false;
    setHolding(false);
    setAway(false);
    latest.current.d.cancel();
  }, []);
  useFocusEffect(useCallback(() => {
    focus.current = {};
    return () => {
      focus.current = null;
      cancel();
    };
  }, [cancel]));

  function current(started: Press) {
    return press.current === started && focus.current === started.focus && latest.current.on.owner() === started.owner;
  }
  useLayoutEffect(() => {
    if (press.current && !current(press.current)) cancel();
  });

  function end(dropped: boolean) {
    const started = press.current;
    if (!held.current) return;
    held.current = false;
    setHolding(false);
    setAway(false);
    if (!started || dropped || awayNow.current || !current(started)) return cancel();
    if (Date.now() - downAt.current < TOO_SHORT_MS) {
      cancel();
      return latest.current.on.nothing?.();
    }
    void d.finish().then((text) => {
      if (!current(started)) return;
      press.current = null;
      if (text.trim()) latest.current.on.said(text.trim());
      else latest.current.on.nothing?.();
    });
  }

  return {
    shown: holding || d.reading,
    away,
    handlers: {
      onStartShouldSetResponder: () => !d.reading,
      // A list scrolling under the finger must not take it away mid-sentence.
      onResponderTerminationRequest: () => false,
      onResponderGrant: (e) => {
        press.current = null;
        y0.current = e.nativeEvent.pageY;
        held.current = false;
        awayNow.current = false;
        const owner = latest.current.on.owner();
        if (!owner || !focus.current) return;
        press.current = { owner, focus: focus.current };
        downAt.current = Date.now();
        held.current = true;
        setHolding(true);
        tick();
        d.begin();
      },
      onResponderMove: (e) => {
        if (!held.current) return;
        const a = e.nativeEvent.pageY < y0.current - AWAY_PX;
        if (a === awayNow.current) return;
        awayNow.current = a;
        setAway(a);
      },
      onResponderRelease: () => end(false),
      onResponderTerminate: () => end(true),
    },
  };
}

const BLUE = [
  { at: 0, color: '#2563EB', opacity: 0.95 },
  { at: 0.32, color: '#3B82F6', opacity: 0.8 },
  { at: 0.62, color: '#93C5FD', opacity: 0.45 },
  { at: 1, color: '#BFDBFE', opacity: 0 },
];
const RED = [
  { at: 0, color: '#EF4444', opacity: 0.6 },
  { at: 0.4, color: '#FCA5A5', opacity: 0.45 },
  { at: 0.7, color: '#FEE2E2', opacity: 0.25 },
  { at: 1, color: '#FEE2E2', opacity: 0 },
];

/** The glow, laid over the bottom of the screen (`style` places it there); `letGo` says what letting go does. */
export function VoiceGlow({ hold, dictation, letGo, style }: { hold: Hold; dictation: Dictation; letGo: string; style?: StyleProp<ViewStyle> }) {
  const rise = useRef(new Animated.Value(0)).current;
  const swell = useRef(new Animated.Value(0)).current;
  const read = useRef(dictation.level);
  read.current = dictation.level;
  useEffect(() => {
    Animated.timing(rise, { toValue: 1, duration: 180, easing: Easing.out(Easing.quad), useNativeDriver: true }).start();
    const tick = setInterval(() => {
      Animated.timing(swell, { toValue: read.current(), duration: TICK_MS, easing: Easing.out(Easing.quad), useNativeDriver: true }).start();
    }, TICK_MS);
    return () => clearInterval(tick);
  }, [rise, swell]);
  const { away } = hold;
  const reading = dictation.reading;
  const stops = away ? RED : BLUE;
  const ink = away ? '#4B5563' : '#FFFFFF';
  return (
    <Animated.View
      pointerEvents="none"
      style={[
        s.glow,
        style,
        { opacity: rise, transform: [{ translateY: rise.interpolate({ inputRange: [0, 1], outputRange: [40, 0] }) }] },
      ]}
    >
      <Animated.View style={[StyleSheet.absoluteFill, { transformOrigin: 'bottom', transform: [{ scaleY: swell.interpolate({ inputRange: [0, 1], outputRange: [1, 1.12] }) }] }]}>
        <Svg width="100%" height="100%">
          <Defs>
            <RadialGradient id="voiceglow" cx="50%" cy="100%" rx="70%" ry="100%" fx="50%" fy="100%">
              {stops.map((p) => (
                <Stop key={p.at} offset={p.at} stopColor={p.color} stopOpacity={p.opacity} />
              ))}
            </RadialGradient>
          </Defs>
          <Rect x="0" y="0" width="100%" height="100%" fill="url(#voiceglow)" />
        </Svg>
      </Animated.View>
      <View style={s.inside}>
        <Text numberOfLines={3} ellipsizeMode="head" style={[s.words, { color: ink }]}>
          {dictation.heard || (reading ? '' : tr('在听…'))}
        </Text>
        <Text style={[s.hint, { color: away ? '#DC2626' : 'rgba(255,255,255,0.92)' }]}>
          {reading ? tr('正在转成文字…') : away ? tr('松手取消') : letGo}
        </Text>
        <Wave level={dictation.level} color={away ? '#EF4444' : '#FFFFFF'} still={reading} />
      </View>
    </Animated.View>
  );
}

/** The loudness of the last few seconds, newest on the right. */
function Wave({ level, color, still }: { level: () => number; color: string; still: boolean }) {
  const [bars, setBars] = useState<number[]>(() => new Array(BARS).fill(0));
  const read = useRef(level);
  read.current = level;
  useEffect(() => {
    if (still) return;
    const tick = setInterval(() => setBars((b) => [...b.slice(1), read.current()]), TICK_MS);
    return () => clearInterval(tick);
  }, [still]);
  return (
    <View style={s.wave}>
      {bars.map((v, i) => (
        <View key={i} style={{ width: 2, borderRadius: 1, height: 3 + Math.round(v * 24), backgroundColor: color }} />
      ))}
    </View>
  );
}

const s = StyleSheet.create({
  glow: { position: 'absolute', left: 0, right: 0, bottom: 0, height: GLOW_HEIGHT },
  inside: { flex: 1, justifyContent: 'flex-end', alignItems: 'center', paddingHorizontal: 28, paddingBottom: 30, gap: 16 },
  words: { fontSize: 18, lineHeight: 27, fontWeight: '500', textAlign: 'center' },
  hint: { fontSize: 13, fontWeight: '500' },
  wave: { height: 30, flexDirection: 'row', alignItems: 'center', gap: 3 },
});
