// What a new task starts with. The composer's tag opens it as a conversation's opens its model
// sheet: the models first, how hard it thinks under them, and one row on top for the Agent they
// belong to. An Agent whose computer lists no models leaves only the Agents. Nothing is asked of
// the computer here: the list came with its Agents (`agents`), and `open` takes what is picked.
import { useState } from 'react';
import { Pressable, ScrollView, StyleSheet, Text, View } from 'react-native';
import type { AgentChoice, AgentChoices } from '../remote/types';
import { modelLabel, pickedEffort, pickModel, startsOn } from './agentPick';
import { AgentRows } from './agentsheet';
import { Icon } from './icons';
import { Frame } from './sheets';
import { useTheme } from './theme';
import { tr } from '../i18n';

export function StartSheet({ choices, agent, model, effort, onAgent, onModel, onEffort, onClose }: {
  choices: AgentChoices;
  agent?: AgentChoice;
  /** The key picked; none is the computer's default. */
  model?: string;
  effort?: string;
  onAgent: (id: string) => void;
  onModel: (key?: string) => void;
  onEffort: (level?: string) => void;
  onClose: () => void;
}) {
  const t = useTheme();
  const models = agent?.models ?? [];
  const [agents, setAgents] = useState(!models.length);
  const picked = pickModel(agent, model);
  const [older, setOlder] = useState(!!picked?.older);
  if (agents || !agent || !models.length) {
    return (
      <Frame visible onClose={onClose}>
        <Text style={[s.title, { color: t.text }]}>{tr('选 Agent')}</Text>
        <AgentRows
          choices={choices}
          picked={agent?.id}
          onPick={(id) => {
            onAgent(id);
            // On to its models, when it has any to pick from.
            if (choices.agents.find((a) => a.id === id)?.models?.length) setAgents(false);
            else onClose();
          }}
        />
      </Frame>
    );
  }
  const shown = models.filter((m) => older || !m.older);
  const hidden = models.length - shown.length;
  const efforts = startsOn(agent, model)?.efforts ?? [];
  const level = pickedEffort(agent, model, effort);
  const row = (key: string | undefined, label: string, detail: string | undefined) => {
    const on = key === picked?.key;
    return (
      <Pressable
        key={key ?? ''}
        accessibilityRole="button"
        accessibilityState={{ selected: on }}
        accessibilityLabel={on ? tr('{label}，已选', { label }) : label}
        onPress={() => {
          onModel(key);
          onClose();
        }}
        style={({ pressed }) => [s.row, { borderColor: t.sep }, pressed && { backgroundColor: t.well }]}
      >
        <View style={{ flex: 1, gap: 2 }}>
          <Text style={{ color: t.text, fontSize: 15 }}>{label}</Text>
          {!!detail && <Text numberOfLines={2} style={{ color: t.dim, fontSize: 13, lineHeight: 18 }}>{detail}</Text>}
        </View>
        {on && <Icon name="check" size={16} width={2.2} color={t.text} />}
      </Pressable>
    );
  };
  return (
    <Frame visible onClose={onClose}>
      <Text style={[s.title, { color: t.text }]}>{tr('选模型')}</Text>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={tr('Agent：{agent}，点这里换', { agent: agent.name })}
        onPress={() => setAgents(true)}
        style={({ pressed }) => [s.agent, { backgroundColor: t.well }, pressed && { opacity: 0.6 }]}
      >
        <Text style={{ color: t.dim, fontSize: 13 }}>Agent</Text>
        <Text numberOfLines={1} style={{ flex: 1, color: t.text, fontSize: 15 }}>{agent.name}</Text>
        <Text style={{ color: t.dim, fontSize: 13 }}>{tr('换')}</Text>
        <Icon name="right" size={13} width={2} color={t.dim} />
      </Pressable>
      <ScrollView style={s.models} keyboardShouldPersistTaps="handled">
        {row(undefined, tr('电脑上的默认'), modelLabel(agent) ?? undefined)}
        {shown.map((m) => row(m.key, m.label, m.detail))}
        {hidden > 0 && (
          <Pressable
            accessibilityRole="button"
            onPress={() => setOlder(true)}
            style={({ pressed }) => [s.row, { borderColor: t.sep }, pressed && { backgroundColor: t.well }]}
          >
            <Text style={{ flex: 1, color: t.dim, fontSize: 15 }}>{tr('更早的型号（{n}）', { n: hidden })}</Text>
          </Pressable>
        )}
      </ScrollView>
      {efforts.length > 0 && (
        <View style={[s.effort, { borderColor: t.sep }]}>
          <Text style={{ color: t.text, fontSize: 15, fontWeight: '600' }}>{tr('强度')}</Text>
          <View style={s.chips}>
            {[undefined, ...efforts].map((x) => {
              const on = x === level;
              const label = x ?? tr('默认');
              return (
                <Pressable
                  key={x ?? ''}
                  accessibilityRole="button"
                  accessibilityLabel={tr('强度 {label}', { label })}
                  accessibilityState={{ selected: on }}
                  onPress={() => onEffort(x)}
                  style={({ pressed }) => [
                    s.chip,
                    { borderColor: on ? t.text : t.line, backgroundColor: on ? t.text : pressed ? t.well : 'transparent' },
                  ]}
                >
                  <Text numberOfLines={1} style={{ color: on ? t.bg : t.text, fontSize: 14 }}>{label}</Text>
                </Pressable>
              );
            })}
          </View>
        </View>
      )}
    </Frame>
  );
}

const s = StyleSheet.create({
  title: { fontSize: 17, fontWeight: '600', marginBottom: 8 },
  agent: { flexDirection: 'row', alignItems: 'center', gap: 10, minHeight: 44, borderRadius: 12, paddingHorizontal: 12, marginBottom: 4 },
  // Room above for the title and the Agent, below for the levels, on a small phone too.
  models: { maxHeight: 340 },
  row: { flexDirection: 'row', alignItems: 'center', gap: 10, minHeight: 48, paddingVertical: 10, paddingHorizontal: 8, borderBottomWidth: 1, borderRadius: 10 },
  effort: { borderTopWidth: 1, paddingTop: 12, marginTop: 4, gap: 10 },
  chips: { flexDirection: 'row', flexWrap: 'wrap', gap: 8 },
  chip: { minWidth: 52, height: 36, paddingHorizontal: 12, borderRadius: 18, borderWidth: 1, alignItems: 'center', justifyContent: 'center' },
});
