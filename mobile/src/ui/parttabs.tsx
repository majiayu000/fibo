// Two parts of one page side by side: a tool call's 输出 and 输入, the 改动 page's 这一轮 and 未提交.
import { Pressable, StyleSheet, Text, View } from 'react-native';
import { useTheme } from './theme';

export function PartTabs<K extends string>({ tabs, on, onPick }: { tabs: { key: K; label: string }[]; on: K; onPick: (key: K) => void }) {
  const t = useTheme();
  return (
    <View style={[s.tabs, { backgroundColor: t.well }]} accessibilityRole="tablist">
      {tabs.map(({ key, label }) => (
        <Pressable
          key={key}
          accessibilityRole="tab"
          accessibilityState={{ selected: key === on }}
          hitSlop={{ top: 7, bottom: 7 }}
          onPress={() => onPick(key)}
          style={[s.tab, key === on ? { backgroundColor: t.card, borderColor: t.line } : { borderColor: 'transparent' }]}
        >
          <Text numberOfLines={1} style={{ fontSize: 13, color: key === on ? t.text : t.dim }}>
            {label}
          </Text>
        </Pressable>
      ))}
    </View>
  );
}

const s = StyleSheet.create({
  tabs: { flex: 1, flexDirection: 'row', borderRadius: 18, padding: 3, gap: 2 },
  tab: { flex: 1, height: 30, borderRadius: 15, borderWidth: 1, alignItems: 'center', justifyContent: 'center' },
});
