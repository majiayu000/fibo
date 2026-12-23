// The new-task page's Agents: all the computer knows, those it cannot start greyed with why.
import { Pressable, ScrollView, StyleSheet, Text, View } from 'react-native';
import type { AgentChoices } from '../remote/types';
import { cannotStart, listed } from './agentPick';
import { Icon } from './icons';
import { useTheme } from './theme';

export function AgentRows({ choices, picked, onPick }: {
  choices: AgentChoices;
  picked?: string;
  onPick: (id: string) => void;
}) {
  const t = useTheme();
  return (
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
  );
}

const s = StyleSheet.create({
  row: { flexDirection: 'row', alignItems: 'center', gap: 10, minHeight: 48, paddingVertical: 10, paddingHorizontal: 8, borderBottomWidth: 1, borderRadius: 10 },
});
