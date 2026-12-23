// What is broken on a computer that still answers, in the words of its own window's strip: the
// states listed here may be old, and nothing else on the phone would say so.
import { StyleSheet, Text, View } from 'react-native';
import { tr } from '../i18n';
import type { Machine } from '../remote/types';
import { useTheme } from './theme';
import { warned } from './warned';

export function Warnings({ m, named }: { m: Machine; named?: boolean }) {
  const t = useTheme();
  const lines = warned(m);
  if (!lines.length) return null;
  return (
    <View accessibilityRole="alert" style={[s.box, { backgroundColor: t.errBg }]}>
      {named && <Text style={{ color: t.text, fontSize: 13, fontWeight: '600' }}>{m.name || tr('电脑')}</Text>}
      {lines.map((line) => (
        <Text key={line} selectable style={{ color: t.err, fontSize: 13, lineHeight: 19 }}>{line}</Text>
      ))}
    </View>
  );
}

const s = StyleSheet.create({
  box: { borderRadius: 12, paddingHorizontal: 12, paddingVertical: 10, gap: 4 },
});
