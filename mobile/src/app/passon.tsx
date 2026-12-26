// Handing a conversation to another Agent: all it would be told, to read before anything starts,
// then 开始. The words go to another provider, so nothing starts from outside this page.
import { router, useLocalSearchParams } from 'expo-router';
import { useEffect, useRef, useState } from 'react';
import { ActivityIndicator, ScrollView, Text, View } from 'react-native';
import { NOT_YET, getMachine, refresh, supports, useHub } from '@/remote/hub';
import { UnknownWrite } from '@/remote/named';
import { readHandover, startHandover } from '@/remote/passOn';
import type { Handover } from '@/remote/types';
import { Btn, Nav, Notice, Wide, useBottom } from '@/ui/kit';
import { useTheme } from '@/ui/theme';
import { tr } from '@/i18n';

type Params = { machine: string; session: string; turn: string; to: string };

export default function PassOn() {
  const p = useLocalSearchParams<Params>();
  return <PassOnDetail key={JSON.stringify(p)} {...p} />;
}

function PassOnDetail({ machine, session, turn, to }: Params) {
  const t = useTheme();
  const bottom = useBottom();
  const { machines } = useHub();
  const m = machines.find((x) => x.id === machine);
  const online = m?.status === 'online';
  const can = supports(m, 'passon') && supports(m, 'passonstart');
  const [read, setRead] = useState<Handover | null>(null);
  const [error, setError] = useState('');
  const [attempt, setAttempt] = useState(0);
  const [picked, setPicked] = useState(to);
  const [starting, setStarting] = useState(false);
  const here = useRef(true);
  useEffect(() => {
    here.current = true;
    return () => { here.current = false; };
  }, []);
  // Kept once read: a connection that comes back must not swap the words under the reader.
  const wanted = online && can && !read;
  useEffect(() => {
    if (!wanted) return;
    let live = true;
    readHandover(machine, session, turn)
      .then((h) => {
        if (!live || !h) return;
        setRead(h);
        setError('');
      })
      .catch((e: Error) => { if (live) setError(e.message); });
    return () => { live = false; };
  }, [wanted, machine, session, turn, attempt]);

  function again() {
    setError('');
    setRead(null);
    setAttempt((n) => n + 1);
  }
  const agent = read?.agents.find((a) => a.id === picked) ?? read?.agents[0];
  async function start() {
    if (!read || !agent || starting) return;
    setStarting(true);
    setError('');
    try {
      const terminal = await startHandover(machine, m?.link.device, { session, turn, to: agent.id, text: read.text });
      if (!m || getMachine(machine)?.link.device !== m.link.device) return;
      void refresh(machine, terminal);
      if (!here.current) return;
      if (terminal) router.replace({ pathname: '/chat', params: { machine, terminal, newConversation: '1' } });
      else router.back();
    } catch (e) {
      if (here.current) setError(e instanceof UnknownWrite ? tr('没收到回音，新会话可能已经开了；再点一次不会开出第二个') : (e as Error).message);
    } finally {
      if (here.current) setStarting(false);
    }
  }

  const why = !online
    ? m?.status === 'connecting' ? tr('正在连接…') : (m?.error ?? tr('电脑没连上'))
    : !can
      ? m?.role && m.role !== 'full' ? tr('这台手机的配对权限不能开始新会话') : tr(NOT_YET)
      : '';
  const name = agent?.name ?? m?.agentNames?.[to] ?? to;
  return (
    <View style={{ flex: 1, backgroundColor: t.bg }}>
      <Nav big title={tr('交给另一个 Agent')} sub={m?.name} />
      {!!why && <Notice text={why} />}
      {read ? (
        <>
          <Text style={{ paddingHorizontal: 18, paddingBottom: 8, fontSize: 13, lineHeight: 19, color: t.dim }}>
            {tr('会发给 {agent} 的话。它在同一个目录开新会话，原来的会话留着不动', { agent: name })}
          </Text>
          {read.agents.length > 1 && (
            <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: 8, paddingHorizontal: 18, paddingBottom: 8 }}>
              {read.agents.map((a) => (
                <Btn key={a.id} label={a.name} primary={a.id === agent?.id} disabled={starting} onPress={() => setPicked(a.id)} style={{ minHeight: 44, justifyContent: 'center' }} />
              ))}
            </View>
          )}
          <ScrollView style={{ flex: 1, marginHorizontal: 12, borderRadius: 14, backgroundColor: t.well }} contentContainerStyle={{ padding: 14 }}>
            <Text selectable style={{ fontSize: 14, lineHeight: 21, color: t.text }}>{read.text}</Text>
          </ScrollView>
        </>
      ) : (
        <View style={{ flex: 1 }}>
          {!why && !error && <ActivityIndicator accessibilityLabel={tr('正在读原来的对话')} style={{ marginTop: 40 }} />}
        </View>
      )}
      <View style={{ paddingHorizontal: 12, paddingTop: 10, paddingBottom: bottom + 8, gap: 8 }}>
        {!!error && <Notice tone="danger" text={error} />}
        {!!error && online && can && !starting && <Btn label={tr('重新读一遍')} onPress={again} style={{ minHeight: 44, justifyContent: 'center' }} />}
        {!!read && !!agent && (
          <>
            <Text style={{ fontSize: 12, lineHeight: 17, color: t.dim, paddingHorizontal: 6 }}>{tr('开始后，原来的会话不再自己接着做。它读原来的记录时可能会问你一次')}</Text>
            <Wide wrap label={starting ? tr('正在开始') : tr('发给 {agent}，开始', { agent: agent.name })} disabled={starting || !!why} onPress={() => void start()} />
          </>
        )}
      </View>
    </View>
  );
}
