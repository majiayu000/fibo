// One todo: your words, what done means, the progress written back, newest first. 接着做 goes
// to the conversation working on it; with none open, 开始 asks which Agent and starts it, as on
// the computer. 标记完成 is yours, with an undo.
import { router, useFocusEffect, useLocalSearchParams } from 'expo-router';
import { useCallback, useEffect, useRef, useState } from 'react';
import { ScrollView, StyleSheet, Text, View } from 'react-native';
import { oops } from '@/actions';
import { tr } from '@/i18n';
import { type Machine, type Todo, getMachine, refresh, supports, useHub, write } from '@/remote/hub';
import { openKey, openOnce } from '@/remote/openRequests';
import { type TodoUndo, currentTodoUndo, outcomeUndo, todoOutcome } from '@/remote/outcome';
import { useAgentChoices } from '@/remote/useAgentChoices';
import { AgentSheet } from '@/ui/agentsheet';
import { pickAgent } from '@/ui/agentPick';
import { Nav, Notice, Wide, useBottom } from '@/ui/kit';
import { agentName } from '@/ui/status';
import { ago, useTheme } from '@/ui/theme';
import { todoSpace } from '@/ui/todos';
import { DueWord, StateWord } from '@/ui/todoWord';

export default function TodoScreen() {
  const { machine, id } = useLocalSearchParams<{ machine: string; id: string }>();
  const { machines } = useHub();
  const m = machines.find((x) => x.id === machine);
  return <TodoDetail key={JSON.stringify([machine, m?.link.device, id])} m={m} machine={machine} id={id} named={machines.length > 1} />;
}

function TodoDetail({ m, machine, id, named }: { m?: Machine; machine: string; id: string; named: boolean }) {
  const t = useTheme();
  const live = m?.todos?.find((x) => x.id === id);
  // Closed, it leaves the list: the screen keeps what it showed, to undo from.
  const seen = useRef<Todo | undefined>(undefined);
  if (live) seen.current = live;
  const todo = live ?? seen.current;
  const [completion, setCompletion] = useState<TodoUndo | null>(null);
  const closed = currentTodoUndo(completion, live);
  // Once a different decision is visible, don't resurrect Undo if the row leaves again.
  useEffect(() => {
    if (completion && !closed) setCompletion(null);
  }, [completion, closed]);
  const [busy, setBusy] = useState(false);
  // Returning to a mounted detail is a new visit for navigation and alerts.
  const visit = useRef<symbol | null>(null);
  useFocusEffect(useCallback(() => {
    visit.current = Symbol();
    return () => { visit.current = null; };
  }, []));
  const bottom = useBottom();
  const device = m?.link.device;
  // A computer that knows `todoadd` also starts a todo when asked to open one.
  const starts = !!live && !live.terminal && !live.session && supports(m, 'open') && supports(m, 'todoadd');
  // An older computer cannot say which Agents it has.
  const asks = starts && supports(m, 'agents');
  const { choices, failed: unread } = useAgentChoices(asks ? m : undefined);
  const [choosing, setChoosing] = useState(false);
  const currentPairing = () => !!device && getMachine(machine)?.link.device === device;

  if (!m || !todo) {
    return (
      <View style={{ flex: 1, backgroundColor: t.bg }}>
        <Nav title={tr('待办')} />
        <Notice text={tr('这个待办不在了')} />
      </View>
    );
  }
  const canClose = !!live && supports(m, 'todooutcome');
  const goesOn = !!live && !!(live.terminal || live.session);
  const canStart = starts || goesOn;
  const notes = [...(todo.notes ?? [])].reverse();

  async function settle() {
    const started = visit.current;
    if (!started || !currentPairing() || (!closed && !live)) return;
    setBusy(true);
    try {
      const fields = closed
        ? todoOutcome({ id: todo!.id, outcome_seen: 'Completed', outcome_version: closed.version }, closed.before)
        : todoOutcome(todo!, 'Completed');
      const receipt = await write<{ version?: unknown }>(machine, 'todooutcome', fields, { device });
      if (currentPairing()) {
        const undo = closed ? null : outcomeUndo(fields.seen, receipt);
        setCompletion(undo && { ...undo, previousVersion: fields.version });
      }
    } catch (e) {
      if (currentPairing() && visit.current === started) oops((e as Error).message);
    } finally {
      if (currentPairing()) await refresh(machine);
      setBusy(false);
    }
  }

  function work() {
    if (!live || !visit.current || !currentPairing()) return;
    if (live.terminal) router.push({ pathname: '/chat', params: { machine, terminal: live.terminal } });
    else if (live.session) router.push({ pathname: '/chat', params: { machine, session: live.session } });
    // With no list to choose from it is the todo's own Agent, which the button names.
    else if (asks && !unread) setChoosing(true);
    else start();
  }

  async function start(agent?: string) {
    const started = visit.current;
    setChoosing(false);
    if (!live || !started || busy || !currentPairing()) return;
    setBusy(true);
    try {
      const ok = await openOnce<{ terminal?: string }>(machine, openKey(machine, device, 'task', live.id, agent),
        { task: live.id, ...(agent ? { agent } : {}) }, [], { device });
      if (currentPairing()) void refresh(machine, ok?.terminal);
      if (currentPairing() && visit.current === started && ok?.terminal) {
        router.push({ pathname: '/chat', params: { machine, terminal: ok.terminal, newConversation: '1' } });
      }
    } catch (e) {
      if (currentPairing() && visit.current === started) oops((e as Error).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <View style={{ flex: 1, backgroundColor: t.bg }}>
      <Nav rule title={tr('待办')} right={!closed && live ? <StateWord todo={live} t={t} lastSeen={m.status !== 'online'} /> : undefined} />
      <ScrollView contentContainerStyle={{ paddingBottom: 16 }}>
        <View style={{ paddingHorizontal: 18, paddingTop: 16, gap: 4 }}>
          <Text selectable style={{ fontSize: 19, lineHeight: 27, fontWeight: '600', color: t.text }}>
            {todo.title}
          </Text>
          {named && !!m.name?.trim() && (
            <Text style={{ fontSize: 13, color: t.dim }}>{m.name.trim()}</Text>
          )}
          <Text style={{ fontSize: 13, color: t.dim }}>
            {[todoSpace(m, todo), agentName(todo), todo.created ? tr('记于 {when}', { when: ago(todo.created) }) : ''].filter(Boolean).join(' · ')}
          </Text>
          <DueWord todo={todo} t={t} />
          {m.status === 'online' && !!live?.waiting_label && (
            <Text style={{ fontSize: 13, fontWeight: '600', color: t.wait }}>{live.waiting_label}</Text>
          )}
        </View>
        {!!todo.said && (
          <>
            <Text style={[s.sec, { color: t.dim }]}>{tr('你说的')}</Text>
            <Text selectable style={[s.box, { backgroundColor: t.well, color: t.text }]}>
              {todo.said}
            </Text>
          </>
        )}
        {(todo.acceptance?.length ?? 0) > 0 && (
          <>
            <Text style={[s.sec, { color: t.dim }]}>{tr('怎样算做完')}</Text>
            <View style={[s.box, { borderWidth: 1, borderColor: t.line, gap: 6 }]}>
              {todo.acceptance!.map((a, i) => (
                <Text key={i} selectable style={{ fontSize: 15, lineHeight: 22, color: t.text }}>
                  {todo.acceptance!.length > 1 ? `· ${a}` : a}
                </Text>
              ))}
            </View>
          </>
        )}
        <Text style={[s.sec, { color: t.dim }]}>{notes.length ? tr('进展 · {n}', { n: notes.length }) : tr('进展')}</Text>
        {notes.length === 0 && <Text style={{ paddingHorizontal: 18, fontSize: 14, color: t.dim }}>{tr('还没有 Agent 写回进展')}</Text>}
        {notes.map((n, i) => (
          <View key={i} style={[s.note, { borderColor: t.sep }]}>
            <Text selectable style={{ fontSize: 14, lineHeight: 21, color: t.text }}>
              {n.text}
            </Text>
            <Text style={{ fontSize: 12, color: t.dim }}>{ago(n.at)}</Text>
          </View>
        ))}
      </ScrollView>
      {closed ? (
        <View style={[s.btns, { borderColor: t.sep, paddingBottom: bottom + 12 }]}>
          <Text style={{ flex: 1, fontSize: 15, color: t.text }}>{tr('已标记完成')}</Text>
          <Wide kind="outline" label={tr('撤销')} disabled={busy} onPress={settle} height={44} />
        </View>
      ) : (
        (canClose || canStart) && (
          <View style={[s.btns, { borderColor: t.sep, paddingBottom: bottom + 12 }]}>
            {canClose && (
              <View style={{ flex: 1 }}>
                <Wide kind="outline" label={tr('标记完成')} disabled={busy} onPress={settle} />
              </View>
            )}
            {canStart && (
              <View style={{ flex: 1 }}>
                <Wide label={goesOn ? tr('接着做') : !asks || unread ? tr('用 {agent} 开始', { agent: agentName(todo) }) : tr('开始')} disabled={busy || (choosing && !choices)} onPress={work} />
              </View>
            )}
          </View>
        )
      )}
      {choosing && asks && !unread && !!choices && (
        <AgentSheet choices={choices} picked={pickAgent(choices, todo.agent)?.id} onPick={start} onClose={() => setChoosing(false)} />
      )}
    </View>
  );
}

const s = StyleSheet.create({
  sec: { paddingHorizontal: 18, paddingTop: 18, paddingBottom: 6, fontSize: 13 },
  box: { marginHorizontal: 18, padding: 12, borderRadius: 14, fontSize: 15, lineHeight: 22, overflow: 'hidden' },
  note: { marginHorizontal: 18, paddingVertical: 10, borderBottomWidth: 1, gap: 3 },
  btns: { flexDirection: 'row', alignItems: 'center', gap: 10, paddingHorizontal: 18, paddingTop: 12, borderTopWidth: 1 },
});
