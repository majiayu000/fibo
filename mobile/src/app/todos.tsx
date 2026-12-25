// 待办: what you wrote down and have not closed, by space, with how far each got. What runs
// now is the home screen's; the conversations nobody touched for days fold in at the foot.
import { router } from 'expo-router';
import { useState } from 'react';
import { Pressable, ScrollView, StyleSheet, Text, View } from 'react-native';
import { tr } from '@/i18n';
import { type Card, type HubState, type Machine, getMachine, supports } from '@/remote/hub';
import { useHubSelector } from '@/remote/selectors';
import { cardTitle } from '@/ui/format';
import { foldLabel, tapSpace } from '@/ui/inbox';
import { SpaceDot } from '@/ui/icons';
import { Group, Nav, Notice, Round } from '@/ui/kit';
import { agentName } from '@/ui/status';
import { TabBar } from '@/ui/tabs';
import { type Theme, ago, useTheme } from '@/ui/theme';
import { DueWord, StateWord } from '@/ui/todoWord';
import { type TodoItem, lastNote, shelveTodos, todoKey, touched, waitingTerminal } from '@/ui/todos';

function Row({ item, t, named }: { item: TodoItem; t: Theme; named: boolean }) {
  const { m, todo } = item;
  const note = lastNote(todo);
  const at = touched(todo);
  const show = () => router.push({ pathname: '/todo', params: { machine: m.id, id: todo.id } });
  // Offline, how many waited is no longer known.
  const waiting = m.status === 'online' ? todo.waiting_label : '';
  return (
    <Pressable
      // With a button inside, the row must not swallow it for screen readers.
      accessible={!waiting}
      accessibilityRole="button"
      onPress={show}
      style={({ pressed }) => [s.row, { borderColor: t.sep }, pressed && { backgroundColor: t.well }]}
    >
      <View style={s.top}>
        <Text numberOfLines={2} style={{ flex: 1, fontSize: 16, lineHeight: 22, color: t.text }}>
          {todo.title}
        </Text>
        <StateWord todo={todo} t={t} lastSeen={m.status !== 'online'} />
      </View>
      {named && !!m.name?.trim() && (
        <Text numberOfLines={1} ellipsizeMode="middle" style={{ fontSize: 13, color: t.dim }}>{m.name.trim()}</Text>
      )}
      {!!note && (
        <Text numberOfLines={2} style={{ fontSize: 13, lineHeight: 19, color: t.dim }}>
          {note}
        </Text>
      )}
      <View style={s.foot}>
        <DueWord todo={todo} t={t} />
        <Text numberOfLines={1} style={{ fontSize: 13, color: t.dim, flexShrink: 1 }}>
          {[agentName(todo), at ? ago(at) : ''].filter(Boolean).join(' · ')}
        </Text>
        {!!waiting && (
          <Pressable
            accessibilityRole="button"
            hitSlop={12}
            onPress={() => {
              // As it is now: the list does not redraw for each conversation's change.
              const terminal = waitingTerminal(getMachine(m.id), todo);
              if (terminal) router.push({ pathname: '/chat', params: { machine: m.id, terminal } });
              else if (todo.waiting && !todo.terminal && todo.session) router.push({ pathname: '/chat', params: { machine: m.id, session: todo.session } });
              else show();
            }}
            style={{ marginLeft: 'auto' }}
          >
            <Text style={{ fontSize: 13, fontWeight: '600', color: t.wait }}>{waiting}</Text>
          </Pressable>
        )}
      </View>
    </Pressable>
  );
}

const selectMachines = (state: HubState) => state.machines;

function sameStaleCards(a: Card[], b: Card[]): boolean {
  if (a === b) return true;
  let ai = 0;
  let bi = 0;
  while (true) {
    while (ai < a.length && !(a[ai].column === 'stale' && !!a[ai].agent)) ai++;
    while (bi < b.length && !(b[bi].column === 'stale' && !!b[bi].agent)) bi++;
    if (ai >= a.length && bi >= b.length) return true;
    if (ai >= a.length || bi >= b.length) return false;
    if (a[ai] !== b[bi]) return false;
    ai++;
    bi++;
  }
}

/** Ignores live non-stale conversation updates that the todos tab never displays. */
function sameTodoMachines(a: Machine[], b: Machine[]): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const x = a[i];
    const y = b[i];
    if (x === y) continue;
    if (
      x.id !== y.id ||
      x.name !== y.name ||
      x.status !== y.status ||
      x.spaces !== y.spaces ||
      x.todos !== y.todos ||
      supports(x, 'todoadd') !== supports(y, 'todoadd') ||
      !sameStaleCards(x.cards, y.cards)
    ) {
      return false;
    }
  }
  return true;
}

export default function Todos() {
  const t = useTheme();
  const machines = useHubSelector(selectMachines, sameTodoMachines);
  const [space, setSpace] = useState<string | null>(null);
  const [staleOpen, setStaleOpen] = useState(false);
  const shelf = shelveTodos(machines, space);
  const named = machines.length > 1;
  const canAdd = machines.some((m) => supports(m, 'todoadd'));
  const unsynced = machines.filter((m) => m.status !== 'online');
  const allSynced = unsynced.length === 0;

  return (
    <View style={{ flex: 1, backgroundColor: t.bg }}>
      <Nav big tab title={shelf.total && allSynced ? tr('待办 · {n}', { n: shelf.total }) : tr('待办')} right={canAdd ? <Round icon="plus" label={tr('记一件待办')} onPress={() => router.push('/todonew')} /> : undefined} />
      {shelf.chips.length > 0 && (
        <View>
          <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={s.chips}>
            {shelf.chips.map((c) => {
              const on = c.space === shelf.filter;
              return (
                <Pressable
                  key={c.space ?? ''}
                  accessibilityRole="button"
                  accessibilityState={{ selected: on }}
                  onPress={() => setSpace(tapSpace(c.space, shelf.filter))}
                  style={[s.chip, { borderColor: on ? t.act : t.line, backgroundColor: on ? t.act : t.card }]}
                >
                  <Text style={{ fontSize: 14, color: on ? t.onAct : t.text }}>{c.space ?? tr('全部')}</Text>
                  {allSynced && <Text style={{ fontSize: 14, fontWeight: '700', color: on ? t.onAct : t.text }}>{c.count}</Text>}
                </Pressable>
              );
            })}
          </ScrollView>
        </View>
      )}
      <ScrollView contentContainerStyle={{ paddingBottom: 16 }}>
        {unsynced.map((m) => <Notice key={m.id} text={tr('{name} 的待办尚未同步', { name: m.name || tr('电脑') })} />)}
        {shelf.groups.length === 0 && allSynced && <Notice text={machines.length ? tr('没有没收尾的待办') : tr('还没有配对电脑')} />}
        {shelf.groups.map((g) => (
          <View key={g.space}>
            <View style={s.grp}>
              <SpaceDot id={g.items[0].todo.space || g.space} size={10} />
              <Text style={{ fontSize: 15, fontWeight: '600', color: t.text }}>{g.space}</Text>
              {allSynced && <Text style={{ fontSize: 14, color: t.dim }}>· {g.items.length}</Text>}
            </View>
            {g.items.map((i) => (
              <Row key={todoKey(i)} item={i} t={t} named={named} />
            ))}
          </View>
        ))}
        {shelf.stale.length > 0 && (
          <Group label={foldLabel(shelf.stale)} open={staleOpen} onPress={() => setStaleOpen(!staleOpen)} />
        )}
        {staleOpen &&
          shelf.stale.map(({ m, c }) => (
            <Pressable
              key={`${m.id}/${c.id}`}
              accessibilityRole="button"
              onPress={() => router.push({ pathname: '/chat', params: { machine: m.id, terminal: c.id } })}
              style={({ pressed }) => [s.row, { borderColor: t.sep }, pressed && { backgroundColor: t.well }]}
            >
              <Text numberOfLines={1} style={{ fontSize: 16, color: t.text }}>
                {cardTitle(c)}
              </Text>
              {named && !!m.name?.trim() && (
                <Text numberOfLines={1} ellipsizeMode="middle" style={{ fontSize: 13, color: t.dim }}>{m.name.trim()}</Text>
              )}
              <Text numberOfLines={1} style={{ fontSize: 13, color: t.dim }}>
                {[agentName(c), c.updated ? ago(c.updated) : ''].filter(Boolean).join(' · ')}
              </Text>
            </Pressable>
          ))}
      </ScrollView>
      <TabBar on="todos" />
    </View>
  );
}

const s = StyleSheet.create({
  chips: { paddingHorizontal: 18, gap: 8, paddingVertical: 10 },
  chip: { height: 36, borderRadius: 18, borderWidth: 1, flexDirection: 'row', alignItems: 'center', gap: 7, paddingHorizontal: 14 },
  grp: { flexDirection: 'row', alignItems: 'center', gap: 8, paddingHorizontal: 18, paddingTop: 14, paddingBottom: 6 },
  row: { gap: 4, paddingVertical: 12, paddingHorizontal: 18, borderBottomWidth: 1 },
  foot: { flexDirection: 'row', alignItems: 'center', gap: 8 },
  top: { flexDirection: 'row', alignItems: 'flex-start', gap: 8 },
});
