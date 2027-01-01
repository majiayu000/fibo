// A conversation as one flat row (the design's new look): project and computer, its
// state in one coloured word on the right; the title; then branch (else directory) and
// what it is doing (else its Agent) in mono.
import type { ReactNode } from 'react';
import { Pressable, type StyleProp, StyleSheet, Text, type TextStyle, View } from 'react-native';
import type { Machine } from '../remote/hub';
import { tr } from '../i18n';
import { cardTitle } from './format';
import type { Shown } from './others';
import { rowSaysFull } from './modes';
import { SpaceMark } from './icons';
import { TITLE_WEIGHT, mono } from './kit';
import { useNow } from './now';
import { questionText, runningFor } from './parse';
import { rowDetail, spaceName, stateLine, statusColor, statusWord, tilde } from './status';
import { ago, useTheme } from './theme';

export { spaceName };

/** 「在跑 · 12 分钟」. Its own component: the clock redraws this word, not the row. */
export function RunningWord({ c, color, style }: { c: Shown; color: string; style?: StyleProp<TextStyle> }) {
  const time = runningFor(c.running_since, useNow());
  return <Text style={[style, { color }]}>{time ? `${stateLine(c)} · ${time}` : stateLine(c)}</Text>;
}

export function Row({
  m,
  c,
  onPress,
  children,
  action,
  right,
  dim,
  last,
  named,
  boxed,
}: {
  m: Machine;
  c: Shown;
  onPress?: () => void;
  /** Under the title instead of the mono line: a command and buttons. */
  children?: ReactNode;
  /** A separate target beside the conversation, also for screen readers. */
  action?: ReactNode;
  /** Replaces the state word. */
  right?: { text: string; color?: string };
  dim?: boolean;
  last?: boolean;
  /** Say which computer: with one online, every row would say the same. An offline one always does. */
  named?: boolean;
  /** Its own card: what asks you stands apart from the rows under it. */
  boxed?: boolean;
}) {
  const t = useTheme();
  const stale = m.status !== 'online';
  // A stopped row says when it stopped, as the computer's sidebar does; one that says what it
  // stopped on has no room for that beside the space's name.
  const word = right?.text ?? (stale ? (m.status === 'syncing' ? tr('上次：{state}', { state: stateLine(c) }) : tr('断开前：{state}', { state: stateLine(c) })) : c.updated && stateLine(c) === statusWord(c) ? `${stateLine(c)} · ${ago(c.updated)}` : stateLine(c));
  const color = right ? (right.color ?? t.dim) : stale ? t.dim : statusColor(c, t);
  const space = spaceName(m, c);
  // 等你回答 says nothing on its own: what it asks, so the row is worth opening from here.
  const asking = !stale && c.phase === 'waiting' && !c.approval && c.waiting ? questionText(c.waiting) : '';
  const title = (
    <Text numberOfLines={2} style={[s.title, { color: dim ? t.dim : t.text }, stale && { opacity: 0.6 }]}>
      {cardTitle(c)}
    </Text>
  );
  const detail = children ?? (
    // A long directory would push off what follows it, such as 「终端已关闭」.
    <Text numberOfLines={1} ellipsizeMode={c.branch ? 'tail' : 'middle'} style={[s.l3, { color: t.dim }, stale && { opacity: 0.6 }]}>
      {[rowSaysFull(c, m.cards) ? c.permission : '', c.branch || tilde(c.cwd), rowDetail(c)].filter(Boolean).join(' · ')}
    </Text>
  );
  return (
    <Pressable
      // With buttons inside, the row must not swallow them for screen readers.
      accessible={!children && !action}
      onPress={onPress}
      style={({ pressed }) => [
        s.row,
        { borderColor: t.sep, backgroundColor: t.bg },
        last && { borderBottomWidth: 0 },
        boxed && [s.boxed, { borderColor: t.line, backgroundColor: t.card }],
        pressed && onPress && { backgroundColor: t.well },
      ]}
    >
      <View style={[s.l1, (stale || dim) && { opacity: 0.6 }]}>
        <SpaceMark name={space} id={c.space || space} />
        <View style={s.fields}>
          <Text numberOfLines={1} style={[s.where, { color: t.dim }]}>
            {named || stale ? `${space} · ${m.name || tr('电脑')}` : space}
          </Text>
          {!right && !stale && c.running_since ? <RunningWord c={c} color={color} style={s.state} /> : <Text style={[s.state, { color }]}>{word}</Text>}
        </View>
      </View>
      {action ? (
        <View style={{ flexDirection: 'row', alignItems: 'center', gap: 10 }}>
          <View style={{ flex: 1, gap: 3 }}>{title}{detail}</View>
          {action}
        </View>
      ) : title}
      {!children && !!asking && (
        <Text numberOfLines={2} style={{ color: t.wait, fontSize: 13, lineHeight: 18 }}>
          {asking}
        </Text>
      )}
      {!action && detail}
    </Pressable>
  );
}

export const rowStyles = StyleSheet.create({
  l1: { flexDirection: 'row', alignItems: 'flex-start', gap: 7 },
  fields: { flex: 1, flexDirection: 'row', alignItems: 'center', flexWrap: 'wrap', columnGap: 8 },
  where: { fontSize: 13, flexGrow: 1, flexShrink: 1 },
  state: { flexGrow: 1, flexShrink: 1, textAlign: 'right', fontSize: 13 },
  title: { fontSize: 16, fontWeight: TITLE_WEIGHT, lineHeight: 22 },
});

const s = StyleSheet.create({
  row: { gap: 3, paddingVertical: 12, paddingHorizontal: 18, borderBottomWidth: 1 },
  ...rowStyles,
  boxed: { borderWidth: 1, borderRadius: 16, marginHorizontal: 12, marginBottom: 10, paddingHorizontal: 14 },
  l3: { fontFamily: mono, fontSize: 12 },
});
