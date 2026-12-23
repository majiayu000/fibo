// One approval, large: what it wants to run in big mono type, what it said just before,
// 拒绝 and 允许, the menu's own 「don't ask again」 option in its
// words (none when the menu has none), and 「拒绝，并写说明…」.
import { router, useFocusEffect, useLocalSearchParams } from 'expo-router';
import { useCallback, useEffect, useRef, useState } from 'react';
import { ScrollView, StyleSheet, Text, View } from 'react-native';
import type { Ask } from '@/ui/parse';
import { approve, canAnswer, deny, oops, saveExplanation } from '@/actions';
import { type Card, type Machine, NOT_YET, remote, supports, useHub } from '@/remote/hub';
import { approvalScope } from '@/remote/agentControl';
import { useAskRead } from '@/remote/useAsk';
import { PAGE_ANSWERS } from '@/ui/answers';
import { cardTitle } from '@/ui/format';
import { SpaceMark } from '@/ui/icons';
import { Btn, Nav, Notice, TITLE_WEIGHT, Wide, mono, useBottom } from '@/ui/kit';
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
  // A card can disappear or change while the user is typing. Keep the dialog
  // and its original target alive independently of the current card.
  const [note, setNote] = useState<{ machine: string; card: Card; ask: Ask } | null>(null);
  const [busy, setBusy] = useState(false);
  const saving = useRef(false);
  const paired = note?.machine === machine && !!note?.ask.device && note.ask.device === m?.link.device;
  const current = paired && terminal === note.card.id && canAnswer(m, note.card, note.ask) && supports(m, 'send');

  async function save(text: string) {
    if (!note || !paired || saving.current) return;
    saving.current = true;
    setBusy(true);
    try {
      if (current) {
        if (!(await deny(note.machine, note.card, note.ask, text))) return;
      } else {
        saveExplanation(note.machine, note.card, note.ask, text);
      }
      setNote(null);
      oops(current
        ? tr('已拒绝，说明已存到原对话草稿，确认后再发送')
        : tr('说明已存到原对话草稿，没有发送'));
    } catch (e) {
      oops((e as Error).message);
    } finally {
      saving.current = false;
      setBusy(false);
    }
  }

  const key = JSON.stringify([machine, m?.link.device, terminal, ...approvalScope(card)]);
  return (
    <>
      <Approval key={key} machine={machine} terminal={terminal} m={m} card={card}
        onTell={(card, ask) => setNote({ machine, card: { ...card }, ask: { ...ask } })} />
      <SayDialog
        visible={!!note}
        busy={busy}
        disabled={!paired}
        title={!paired ? tr('配对已变化，说明没有保存，请复制后再关闭')
          : current ? tr('拒绝审批，说明留在原对话草稿里') : tr('审批或权限已变化，说明没有发送')}
        placeholder={tr('比如：先别推，等我回来看一眼')}
        action={current ? tr('拒绝并存草稿') : tr('存到原对话草稿')}
        onClose={() => { if (!saving.current) setNote(null); }}
        onSend={save}
      />
    </>
  );
}

function Approval({ machine, terminal, m, card, onTell }: {
  machine: string; terminal: string; m?: Machine; card?: Card; onTell: (card: Card, ask: Ask) => void;
}) {
  const t = useTheme();
  const bottom = useBottom();
  const online = m?.status === 'online';
  const { ask, why, retry } = useAskRead(machine, card, online, m?.link.device);
  const [said, setSaid] = useState('');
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
  const settled = useSettled(JSON.stringify([ask.device, ask.instance, ask.subject, ask.note, ask.detail, ask.always]));
  const off = busy || !settled.ready;
  const gone = !card?.approval;
  const can = !!card && canAnswer(m, card, ask);
  const space = m && card ? spaceName(m, card) : '';

  async function run(f: () => Promise<boolean>) {
    const started = visit.current;
    if (!started || answering.current || !settled.passes()) return;
    answering.current = true;
    setBusy(true);
    try {
      const done = await f();
      if (done && visit.current === started) {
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
            ) : online && why && card.wait_instance && supports(m, 'answer') && supports(m, 'approvalscope') ? (
              <View style={{ gap: 10 }}>
                <Notice text={tr('没读到审批内容：{why}。读到之前不能在这里回答，会自动再试。', { why })} />
                <Btn label={tr('现在再试')} onPress={retry} />
              </View>
            ) : online && (
              <Notice text={!supports(m, 'answer') ? tr('这台手机的权限是「只看」，不能答审批')
                : !supports(m, 'approvalscope') ? tr(NOT_YET)
                  : !card.wait_instance ? tr('无法确认这次审批，请在电脑上处理')
                    : tr('审批信息还未核实，请稍候或在电脑上处理')} />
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
              <Wide kind="outline" height={46} label={tr('拒绝，并写说明…')} disabled={off} onPress={() => { if (settled.passes()) onTell(card, ask); }} textStyle={{ fontSize: 15, fontWeight: '500' }} />
            )}
          </View>
        )}
        {gone && card && <Notice text={tr('电脑上这个审批已经答过或者取消了。')} />}
      </ScrollView>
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
