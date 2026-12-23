// What another conversation asks while this one is open, in one line under the title.
import { router } from 'expo-router';
import { Pressable, Text } from 'react-native';
import type { asksElsewhereLine } from './inbox';
import { useTheme } from './theme';

export function Elsewhere({ line }: { line: NonNullable<ReturnType<typeof asksElsewhereLine>> }) {
  const t = useTheme();
  const { one, text, go } = line;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`${text} · ${go}`}
      onPress={() => (one ? router.push({ pathname: '/chat', params: { machine: one.m.id, terminal: one.c.id } }) : router.dismissTo('/'))}
      style={({ pressed }) => [{ flexDirection: 'row', alignItems: 'center', gap: 10, minHeight: 44, paddingHorizontal: 18, borderBottomWidth: 1, borderColor: t.sep }, pressed && { backgroundColor: t.well }]}
    >
      <Text numberOfLines={1} style={{ fontSize: 14, flex: 1, color: t.wait }}>{text}</Text>
      <Text style={{ fontSize: 13, color: t.dim }}>{go}</Text>
    </Pressable>
  );
}
