// Saved messages holding the words searched for, under the conversations the search page found by
// name. Each computer says its own state: searching, nothing, away, too old to be asked.
import { router } from 'expo-router';
import { ActivityIndicator, Pressable, StyleSheet, Text, View } from 'react-native';
import { type Machine, NOT_YET, supports } from '../remote/hub';
import type { Place } from '../remote/messageSearch';
import type { Match } from '../remote/types';
import { chatOf, pieces } from './found';
import { Btn, TITLE_WEIGHT } from './kit';
import { spaceName } from './status';
import { ago, useTheme } from './theme';
import { tr } from '../i18n';

function Hit({ m, hit, query }: { m: Machine; hit: Match; query: string }) {
  const t = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      onPress={() => router.push({ pathname: '/chat', params: chatOf(m, hit) })}
      style={({ pressed }) => [s.hit, { borderColor: t.sep }, pressed && { backgroundColor: t.well }]}
    >
      <View style={s.line}>
        <Text numberOfLines={1} style={[s.small, { color: t.dim, flexShrink: 1 }]}>{[spaceName(m, hit), hit.agent_name].filter(Boolean).join(' · ')}</Text>
        <Text style={[s.small, { color: t.dim, marginLeft: 'auto', paddingLeft: 8 }]}>{ago(hit.at)}</Text>
      </View>
      <Text numberOfLines={1} style={[s.title, { color: t.text }]}>{hit.title}</Text>
      <Text numberOfLines={3} style={[s.said, { color: t.dim }]}>
        {hit.role === 'user' ? tr('你：') : ''}
        {pieces(hit.text, query, hit.highlights).map((p, n) => <Text key={n} style={p.on && { color: t.text, fontWeight: '600' }}>{p.text}</Text>)}
      </Text>
    </Pressable>
  );
}

/** `named`: more than one computer is paired, so each says which it is. */
export function FoundMessages({ m, place, query, space, named, onMore }: {
  m: Machine;
  place: Place | undefined;
  query: string;
  /** Only this space's, as the conversations above. */
  space: string | null;
  named: boolean;
  onMore: () => void;
}) {
  const t = useTheme();
  const note = (text: string) => <Text style={[s.note, { color: t.dim }]}>{text}</Text>;
  // A computer predating space_name still pages over all spaces.
  const hits = place?.hits.filter((h) => space === null || spaceName(m, h) === space) ?? [];
  const searching = place?.status === 'searching';
  return (
    <View>
      <Text accessibilityRole="header" style={[s.head, { color: t.dim }]}>{named ? tr('消息 · {name}', { name: m.name || tr('电脑') }) : tr('消息')}</Text>
      {m.status === 'connecting' || m.status === 'syncing' ? (
        note(tr('连上后会搜这台的消息'))
      ) : m.status !== 'online' ? (
        note(tr('没连上，搜不了这台的消息'))
      ) : !supports(m, 'search') ? (
        note(tr(NOT_YET))
      ) : (
        <>
          {hits.map((h, n) => <Hit key={`${h.session} ${h.at} ${n}`} m={m} hit={h} query={query} />)}
          {(!place || searching) && (
            <View style={s.busy}>
              <ActivityIndicator size="small" color={t.dim} />
              <Text style={{ fontSize: 13, color: t.dim }}>{tr('正在搜消息')}</Text>
            </View>
          )}
          {place?.status === 'failed' && (
            <View style={s.busy}>
              <Text style={{ flex: 1, fontSize: 13, lineHeight: 18, color: t.err }}>{tr('没搜成：{why}', { why: place.error })}</Text>
              <Btn label={tr('重试')} onPress={onMore} />
            </View>
          )}
          {place?.status === 'done' && !hits.length && !place.next && note(tr('没有消息提到它'))}
          {place?.status === 'done' && !!place.next && <Btn label={tr('更早的消息')} onPress={onMore} style={{ marginHorizontal: 18, marginVertical: 10, minHeight: 44, justifyContent: 'center' }} />}
        </>
      )}
    </View>
  );
}

const s = StyleSheet.create({
  head: { fontSize: 13, paddingHorizontal: 18, paddingTop: 18, paddingBottom: 4 },
  note: { fontSize: 13, lineHeight: 19, paddingHorizontal: 18, paddingVertical: 6 },
  busy: { flexDirection: 'row', alignItems: 'center', gap: 10, minHeight: 44, paddingHorizontal: 18 },
  hit: { gap: 3, paddingVertical: 11, paddingHorizontal: 18, borderBottomWidth: 1 },
  line: { flexDirection: 'row', alignItems: 'center' },
  small: { fontSize: 13 },
  title: { fontSize: 16, lineHeight: 22, fontWeight: TITLE_WEIGHT },
  said: { fontSize: 13, lineHeight: 19 },
});
