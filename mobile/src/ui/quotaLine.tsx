// Quota at a glance: the fullest window of each Agent, on each computer's card under 我的. The
// home screen shows none: a line there read as part of the list it sat over (2026-11-09).
// As on 额度, every reading comes from the paired computer itself; the phone asks nobody else.
import { useFocusEffect } from 'expo-router';
import { useCallback, useSyncExternalStore } from 'react';
import { StyleSheet, View } from 'react-native';
import { tr } from '@/i18n';
import { type Machine, remote, supports } from '@/remote/hub';
import { type QuotaLevel, type QuotaReading, quotaForPairing, quotaStore } from '@/store/quota';
import { type Tight, shortWindow, tightWindows } from './parse';
import { useNow } from './now';
import { agentName } from './status';
import { type Theme } from './theme';

/** A glance can be minutes old; 额度 itself reads every minute while it is open. */
const GLANCE_MS = 5 * 60_000;

/** One online computer's fullest windows, kept fresh while this screen shows. */
export function useTightWindows(m: Machine): Tight[] {
  const { id, link: { device } } = m;
  const store = quotaStore(id);
  const saved = quotaForPairing(useSyncExternalStore(store.subscribe, store.get), device);
  const r = supports(m, 'quota') ? remote(id) : null;
  const now = useNow();
  useFocusEffect(
    useCallback(() => {
      if (!r) return;
      let live = true;
      const load = () => r
        .request<{ agents?: QuotaReading[] }>('quota', {})
        .then((q) => {
          if (live && remote(id) === r) return store.set({ device, agents: q.agents ?? [] });
        })
        // The line keeps what this pairing last said; 额度 is where a failure is told.
        .catch(() => undefined);
      load();
      const timer = setInterval(load, GLANCE_MS);
      return () => {
        live = false;
        clearInterval(timer);
      };
    }, [id, device, r, store]),
  );
  return r ? tightWindows([{ machine: m.name || tr('电脑'), agents: saved }], now) : [];
}

export function tightWords(q: Tight, named: boolean) {
  return `${named ? `${q.machine} · ` : ''}${agentName(q)} ${shortWindow(q.minutes)} ${q.used}%`;
}

export function Bar({ used, level, t, width }: { used: number; level?: QuotaLevel; t: Theme; width?: number }) {
  return (
    <View style={[s.track, { backgroundColor: t.empty }, width ? { width } : { alignSelf: 'stretch' }]}>
      <View style={[s.fill, { width: `${Math.min(used, 100)}%`, backgroundColor: level ? t[level] : t.dim }]} />
    </View>
  );
}

const s = StyleSheet.create({
  track: { height: 5, borderRadius: 3, overflow: 'hidden' },
  fill: { height: 5, borderRadius: 3 },
});
