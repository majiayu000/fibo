// The new-task page's Agents: all the computer knows, those it cannot start greyed with why.
import { Pressable, ScrollView, StyleSheet, Text, View } from 'react-native';
import type { AgentChoices } from '../remote/types';
import { cannotStart, listed } from './agentPick';
import { Icon } from './icons';
import { Frame } from './sheets';
import { useTheme } from './theme';
import { tr } from '../i18n';

export function AgentSheet({ choices, picked, onPick, onClose }: {
  choices: AgentChoices;
  picked?: string;
  onPick: (id: string) => void;
  onClose: () => void;
}) {
  const t = useTheme();
  return (
    <Frame visible onClose={onClose}>
      <Text style={[s.title, { color: t.text }]}>{tr('选 Agent')}</Text>
      <ScrollView style={{ maxHeight: 420 }}>
        {listed(choices).map((a) => {
          const why = cannotStart(a);
          return (
            <Pressable
              key={a.id}
              accessibilityRole="button"
              accessibilityState={{ selected: a.id === picked, disabled: !!why }}
              disabled={!!why}
              onPress={() => onPick(a.id)}
              style={({ pressed }) => [s.row, { borderColor: t.sep }, pressed && { backgroundColor: t.well }]}
            >
              <View style={{ flex: 1, gap: 2 }}>
                <Text style={{ color: why ? t.dim : t.text, fontSize: 15 }}>{a.name}</Text>
                {!!why && <Text style={{ color: t.dim, fontSize: 13, lineHeight: 18 }}>{why}</Text>}
              </View>
              {a.id === picked && <Icon name="check" size={16} width={2.2} color={t.text} />}
            </Pressable>
          );
        })}
      </ScrollView>
    </Frame>
  );
}

const s = StyleSheet.create({
  title: { fontSize: 17, fontWeight: '600', marginBottom: 8 },
  row: { flexDirection: 'row', alignItems: 'center', gap: 10, minHeight: 48, paddingVertical: 10, paddingHorizontal: 8, borderBottomWidth: 1, borderRadius: 10 },
});
