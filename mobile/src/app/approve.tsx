// One approval, large: what it wants to run in big mono type, what it said just before,
// 拒绝 and 允许, the menu's own 「don't ask again」 option in its
// words (none when the menu has none), and 「拒绝，并告诉它…」.
import { router, useFocusEffect, useLocalSearchParams } from 'expo-router';
import { useCallback, useEffect, useRef, useState } from 'react';
import { ScrollView, StyleSheet, Text, View } from 'react-native';
import { approve, deny, oops } from '@/actions';
import { type Card, type Machine, NOT_YET, remote, supports, useHub } from '@/remote/hub';
import { approvalScope, useAsk } from '@/remote/useAsk';
import { PAGE_ANSWERS } from '@/ui/answers';
import { cardTitle } from '@/ui/format';
import { SpaceMark } from '@/ui/icons';
import { Nav, Notice, TITLE_WEIGHT, Wide, mono, useBottom } from '@/ui/kit';
import { spaceName } from '@/ui/row';
import { agentName } from '@/ui/status';
import { SayDialog } from '@/ui/sheets';
import { ago, useTheme } from '@/ui/theme';
import { useSettled } from '@/ui/useHold';
import { tr } from '@/i18n';

export default function Approve() {
  const { machine, terminal } = useLocalSearchParams<{ machine: string; terminal: string }>();
  const { machines } = useHub();
  const m = machines.find((x) => x.id === machine);
  const card = m?.cards.find((c) => c.id === terminal);
  // A terminal can name another conversation or turn while this route stays open.
  const key = JSON.stringify([machine, terminal, ...approvalScope(card)]);
  return <Approval key={key} machine={machine} terminal={terminal} m={m} card={card} />;
}

function Approval({ machine, terminal, m, card }: { machine: string; terminal: string; m?: Machine; card?: Card }) {
  const t = useTheme();
  const bottom = useBottom();
  const online = m?.status === 'online';
  const ask = useAsk(machine, card, online);
  const [said, setSaid] = useState('');
  const [telling, setTelling] = useState(false);
  const [busy, setBusy] = useState(false);
  const answering = useRef(false);
  const visit = useRef<symbol | null>(null);
  useFocusEffect(useCallback(() => {
    visit.current = Symbol();
    return () => { visit.current = null; };
  }, []));

  // What it said just before asking: the last message of this conversation.
  const session = card?.session;
  useEffect(() => {
    const r = online ? remote(machine) : null;
    if (!r || !session) return;
    let live = true;
    r.request<{ session?: string; messages?: { role: string; text: unknown }[] }>('chat', { terminal, session, limit: 4 })
      .then((p) => {
        if (!live || p.session !== session) return;
        const last = [...(p.messages ?? [])].reverse().find((x) => x.role === 'agent');
        setSaid(last ? String(last.text).trim().split('\n')[0].slice(0, 160) : '');
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [online, machine, terminal, session]);

  // What it asks arrives after the page does; 允许 waits until that has been up a moment.
  const settled = useSettled(JSON.stringify([ask.subject, ask.note, ask.detail, ask.always]));
  const off = busy || !settled.ready;
  const gone = !card?.approval;
  const can = !!card?.session && supports(m, 'approvalscope');
  const space = m && card ? spaceName(m, card) : '';

  async function run(f: () => Promise<boolean>, closeTell = false) {
    const started = visit.current;
    if (!started || answering.current || !settled.passes()) return;
    answering.current = true;
    setBusy(true);
    try {
      const done = await f();
      if (done && visit.current === started) {
        if (closeTell) setTelling(false);
        router.back();
      }
    } catch (e) {
      if (visit.current === started) oops((e as Error).message);
    } finally {
      answering.current = false;
      setBusy(false);
    }
  }

  return (
    <View style={{ flex: 1, backgroundColor: t.bg }}>
      <Nav />
      <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ paddingHorizontal: 18, paddingTop: 4, paddingBottom: bottom + 16, gap: 16 }}>
        <View style={s.head}>
          <SpaceMark name={space || 'M'} id={card?.space || space || machine} size={56} radius={16} />
          <View style={{ flex: 1, gap: 3 }}>
            <Text style={[s.title, { color: t.text }]} numberOfLines={2}>
              {card ? cardTitle(card) : tr('审批')}
            </Text>
            <Text style={{ fontSize: 15, color: gone ? t.dim : t.wait, fontWeight: '500' }}>{gone ? tr('已经不在等了') : tr('等你批准')}</Text>
            <Text style={{ fontSize: 13, color: t.dim }} numberOfLines={1}>
              {[m?.name, space, agentName(card), card?.updated ? ago(card.updated) : ''].filter(Boolean).join(' · ')}
            </Text>
          </View>
        </View>
        {!online && <Notice text={m?.error ?? tr('电脑没连上')} />}
        {card?.approval && (
          <View style={[s.box, { borderColor: t.dark ? 'rgba(240,136,62,0.45)' : 'rgba(187,77,0,0.35)', backgroundColor: t.card }]}>
            <Text style={{ fontSize: 14, color: t.wait, fontWeight: '500' }}>{/^edit|write|create/i.test(ask.kind) ? tr('它要改') : tr('它要运行')}</Text>
            {!!ask.note && (
              <Text selectable style={{ fontSize: 15, color: t.text, lineHeight: 22 }}>
                {ask.note}
              </Text>
            )}
            <Text selectable style={[s.cmd, { backgroundColor: t.well, color: t.text }]}>
              {ask.subject}
            </Text>
            {!!ask.detail && (
              <Text selectable style={[s.detail, { backgroundColor: t.well, color: t.dim }]}>
                {ask.detail}
              </Text>
            )}
            {ask.truncated && <Text style={{ fontSize: 13, color: t.wait }}>{tr('电脑只读到这些，上面还有。打开终端能看全。')}</Text>}
            {!!said && (
              <Text style={{ fontSize: 13, color: t.dim, lineHeight: 20 }}>
                {tr('它刚才说：「{said}」', { said })}
              </Text>
            )}
            {can ? (
              <View style={{ flexDirection: 'row', gap: 10 }}>
                {/* The same order as a row's buttons (answers.ts): 允许 last. */}
                {PAGE_ANSWERS.map((b) => (
                  <View key={b} style={{ flex: 1 }}>
                    {b === 'deny' ? (
                      <Wide label={tr('拒绝')} kind="danger" disabled={off} onPress={() => run(() => deny(machine, card, ask))} textStyle={{ fontSize: 17 }} />
                    ) : (
                      <Wide
                        label={tr('允许')}
                        kind="allow"
                        disabled={off}
                        onPress={() => run(() => approve(machine, card, ask))}
                        textStyle={{ fontSize: 17 }}
                      />
                    )}
                  </View>
                ))}
              </View>
            ) : online && (
              <Notice text={supports(m, 'approvalscope')
                ? tr('审批所属的对话已变，请重新打开审批')
                : supports(m, 'answer') ? tr(NOT_YET) : tr('这台手机的权限是「只看」，不能答审批')} />
            )}
          </View>
        )}
        {card?.approval && can && (
          <View style={{ gap: 8 }}>
            {!!ask.always && (
              <Wide
                kind="outline"
                height={46}
                wrap
                label={ask.always}
                disabled={off}
                onPress={() => run(() => approve(machine, card, ask, true))}
                textStyle={{ fontSize: 15, fontWeight: '500' }}
              />
            )}
            {supports(m, 'send') && (
              <Wide kind="outline" height={46} label={tr('拒绝，并告诉它…')} disabled={busy} onPress={() => setTelling(true)} textStyle={{ fontSize: 15, fontWeight: '500' }} />
            )}
          </View>
        )}
        {gone && card && <Notice text={tr('电脑上这个审批已经答过或者取消了。')} />}
      </ScrollView>
      <SayDialog
        visible={telling}
        title={tr('拒绝，并告诉它')}
        placeholder={tr('比如：先别推，等我回来看一眼')}
        action={tr('拒绝并发送')}
        onClose={() => setTelling(false)}
        onSend={(text) => {
          if (!card) return;
          run(() => deny(machine, card, ask, text), true);
        }}
      />
    </View>
  );
}

const s = StyleSheet.create({
  head: { flexDirection: 'row', gap: 14, alignItems: 'center' },
  title: { fontSize: 19, fontWeight: TITLE_WEIGHT },
  box: { borderWidth: 1.5, borderRadius: 22, padding: 16, gap: 14 },
  cmd: { fontFamily: mono, fontSize: 20, lineHeight: 29, borderRadius: 14, padding: 14, overflow: 'hidden' },
  detail: { fontFamily: mono, fontSize: 13, lineHeight: 19, borderRadius: 14, padding: 12, overflow: 'hidden' },
});
