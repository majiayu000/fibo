// Finding a conversation: words in its title, space or directory, and the spaces to narrow to,
// including historical spaces. 稍后提醒, 已标记完成 and the ended ones are found too.
// Under them, the messages holding the words, closed conversations' included, as each computer
// finds them.
import { router } from 'expo-router';
import { useMemo, useState } from 'react';
import { Pressable, ScrollView, StyleSheet, Text, TextInput, View } from 'react-native';
import { tr } from '@/i18n';
import { type Machine, useHub } from '@/remote/hub';
import { LONGEST_QUERY, worthAsking } from '@/remote/messageSearch';
import { useMessageSearch } from '@/remote/useMessageSearch';
import { FoundMessages } from '@/ui/foundMessages';
import { Icon } from '@/ui/icons';
import { arrange, itemKey, namesComputer, searchCards, searchScope } from '@/ui/inbox';
import { type Shown, chatParams } from '@/ui/others';
import { back, noOutline, useBottom, useTop } from '@/ui/kit';
import { Row } from '@/ui/row';
import { SpaceChips } from '@/ui/spacechips';
import { useTheme } from '@/ui/theme';

const open = (m: Machine, c: Shown) => router.push({ pathname: '/chat', params: chatParams(m.id, c) });

export default function Search() {
  const t = useTheme();
  const top = useTop();
  const bottom = useBottom();
  const { machines } = useHub();
  const [query, setQuery] = useState('');
  const [space, setSpace] = useState<string | null>(null);
  const a = useMemo(() => arrange(machines, []), [machines]);
  const { chips, filter } = useMemo(() => searchScope(a, space), [a, space]);
  const found = useMemo(() => searchCards(a, query, filter), [a, query, filter]);
  const asked = query.trim().length > 0 || filter !== null;
  const named = namesComputer(machines);
  const messages = useMessageSearch(query, filter);
  const inMessages = worthAsking(query) && machines.length > 0;
  return (
    <View style={{ flex: 1, backgroundColor: t.bg }}>
      <View style={[s.head, { paddingTop: top + 9 }]}>
        <View style={[s.field, { borderColor: t.line, backgroundColor: t.card }]}>
          <Icon name="search" size={18} width={2} color={t.dim} />
          <TextInput
            accessibilityLabel={tr('搜索会话')}
            autoFocus
            value={query}
            onChangeText={setQuery}
            maxLength={LONGEST_QUERY}
            placeholder={tr('搜标题、目录或消息')}
            placeholderTextColor={t.dim}
            returnKeyType="search"
            style={[s.input, { color: t.text }, noOutline]}
          />
          {query.length > 0 && (
            <Pressable accessibilityRole="button" accessibilityLabel={tr('清空')} hitSlop={10} onPress={() => setQuery('')}>
              <Icon name="close" size={16} width={2} color={t.dim} />
            </Pressable>
          )}
        </View>
        <Pressable accessibilityRole="button" hitSlop={8} onPress={back} style={s.cancel}>
          <Text style={{ fontSize: 15, color: t.text }}>{tr('取消')}</Text>
        </Pressable>
      </View>
      <SpaceChips chips={chips} filter={filter} onPick={setSpace} />
      <ScrollView keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag" contentContainerStyle={{ paddingBottom: bottom + 16 }}>
        {asked && <Text style={[s.count, { color: t.dim }]}>{found.length > 0 ? tr('找到 {n} 个', { n: found.length }) : inMessages ? tr('标题和目录里没有找到') : tr('没有找到')}</Text>}
        {asked && found.map((i, n) => <Row key={itemKey(i)} m={i.m} c={i.c} named={named} last={n === found.length - 1} onPress={() => open(i.m, i.c)} />)}
        {inMessages && machines.map((m) => (
          <FoundMessages key={m.id} m={m} place={messages.place(m)} query={query} space={filter} named={machines.length > 1} onMore={() => messages.more(m)} />
        ))}
      </ScrollView>
    </View>
  );
}

const s = StyleSheet.create({
  head: { flexDirection: 'row', alignItems: 'center', gap: 10, paddingHorizontal: 18, paddingBottom: 10 },
  field: { flex: 1, minWidth: 0, height: 44, borderWidth: 1, borderRadius: 22, flexDirection: 'row', alignItems: 'center', gap: 8, paddingHorizontal: 14 },
  input: { flex: 1, minWidth: 0, fontSize: 15, padding: 0 },
  cancel: { minHeight: 44, justifyContent: 'center' },
  count: { fontSize: 13, paddingHorizontal: 18, paddingVertical: 6 },
});
