// The top of a conversation: its title, where it is and its state, what its terminal can show,
// and the line for what asks you in another one.
import { router } from 'expo-router';
import { Pressable, Text, View } from 'react-native';
import { tr } from '../i18n';
import type { Machine } from '../remote/hub';
import { cardTitle } from './format';
import type { asksElsewhereLine } from './inbox';
import { Nav, Pill } from './kit';
import { type Shown, chatParams } from './others';
import { RunningWord, spaceName } from './row';
import { statusColor } from './status';
import { useTheme } from './theme';

/** `c` is what names it: its card, or what was last known of it, then without `live`. */
export function ChatNav({ m, c, live, named, onDiff, onTerminal }: { m?: Machine; c?: Shown; live: boolean; named: boolean; onDiff?: () => void; onTerminal?: () => void }) {
  const t = useTheme();
  return (
    <Nav
      rule
      title={c ? cardTitle(c) : tr('对话')}
      sub={
        <View style={{ flexDirection: 'row', alignItems: 'baseline' }}>
          <Text numberOfLines={1} style={{ fontSize: 12, color: t.dim, flexShrink: 1 }}>
            {[m && c ? spaceName(m, c) : '', named ? m?.name : '', c?.branch].filter(Boolean).join(' · ')}
          </Text>
          {c && live && (
            <>
              <Text style={{ fontSize: 12, color: t.dim, flexShrink: 0, marginHorizontal: 3 }}>·</Text>
              <RunningWord c={c} color={statusColor(c, t)} style={{ fontSize: 12, flexShrink: 0 }} />
            </>
          )}
        </View>
      }
      right={
        onDiff && onTerminal ? (
          <Pill
            items={[
              { icon: 'diff', label: tr('改动'), onPress: onDiff },
              { icon: 'terminal', label: tr('终端最后几行'), onPress: onTerminal },
            ]}
          />
        ) : undefined
      }
    />
  );
}

export function ElsewhereLine({ line }: { line: ReturnType<typeof asksElsewhereLine> }) {
  const t = useTheme();
  if (!line) return null;
  const { one } = line;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`${line.text} · ${line.go}`}
      onPress={() => (one ? router.push({ pathname: '/chat', params: chatParams(one.m.id, one.c) }) : router.dismissTo('/'))}
      style={({ pressed }) => [{ flexDirection: 'row', alignItems: 'center', gap: 10, minHeight: 44, paddingHorizontal: 18, borderBottomWidth: 1, borderColor: t.sep }, pressed && { backgroundColor: t.well }]}
    >
      <Text numberOfLines={1} style={{ fontSize: 14, flex: 1, color: t.wait }}>{line.text}</Text>
      <Text style={{ fontSize: 13, color: t.dim }}>{line.go}</Text>
    </Pressable>
  );
}
