// The home screen: every paired computer's conversations, what needs you first as cards you can
// answer here. What runs and what waits to be checked fold under them, so none of it pushes the
// other off the screen. Swipe left for 已处理, right for 稍后提醒, with a moment to undo. What you
// wrote while a computer was away waits under 「未发送」. Chips under the title show one space
// alone; spaces put aside on the computer are named at the foot, each can be taken back.
import { router } from 'expo-router';
import { type ComponentRef, type ReactElement, useEffect, useMemo, useRef, useState } from 'react';
import { Platform, Pressable, ScrollView, StyleSheet, Text, View } from 'react-native';
import { BlurTargetView } from 'expo-blur';
import { approve, deny, oops, settle } from '@/actions';
import { tk, tr } from '@/i18n';
import { type Card, type Machine, lastSnapshotAt, reconnect, supports, useHub } from '@/remote/hub';
import { SNOOZE } from '@/remote/outcome';
import { approvalScope, useAsk } from '@/remote/useAsk';
import { setInboxView, useInboxView } from '@/store/inboxView';
import { drop, useOutbox } from '@/store/outbox';
import { rowAnswers } from '@/ui/answers';
import { BlurTop } from '@/ui/blurtop';
import { CmdPreview } from '@/ui/cmdpreview';
import { SpaceMark } from '@/ui/icons';
import { Btn, Group, Round, TITLE_WEIGHT, Wide, mono, useTop } from '@/ui/kit';
import { QuietSpaces } from '@/ui/quietspaces';
import { Row, rowStyles, spaceName } from '@/ui/row';
import { SpaceChips } from '@/ui/spacechips';
import { StickyBelow, StickyOffset } from '@/ui/sticky';
import { chipSpace } from '@/ui/spaces';
import { FiboTitle } from '@/ui/fibomark';
import { getDraft, setDraft } from '@/store/draft';
import { type Arranged, type Item, arrange, connectionLine, elsewhereLine, foldLabel, itemKey, pulse, namesComputer, offlineRows, restLabel, runningShown, shelve } from '@/ui/inbox';
import { TabBar } from '@/ui/tabs';
import { statusColor } from '@/ui/status';
import { Swipe, justSwiped } from '@/ui/swipe';
import { TrustAsk } from '@/ui/trust';
import { UpdateAsk } from '@/ui/update';
import { ago, type Theme, useTheme } from '@/ui/theme';
import { useHold, useSettled } from '@/ui/useHold';

const open = (m: Machine, c: Card) => {
  if (!justSwiped()) router.push({ pathname: '/chat', params: { machine: m.id, terminal: c.id } });
};

/** Long enough for the refresh an answer asks for to come back. */
const ANSWER_SHOWS_MS = 1000;

function run(p: Promise<unknown>) {
  p.catch((e) => oops((e as Error).message));
}

// What the row's buttons answer: a new command, or the row moving, and a tap waits again.
function ApprovalRow({ m, c, t, place, named }: Item & { t: Theme; place: string; named: boolean }) {
  const online = m.status === 'online';
  const ask = useAsk(m.id, c, online);
  const can = !!c.session && supports(m, 'approvalscope');
  const [lines, setLines] = useState<number | null>(null);
  const buttons = rowAnswers(ask, lines, can);
  // A change from 看全文 to 允许 is a new button under the finger: the wait starts again.
  const settled = useSettled(JSON.stringify([...approvalScope(c), ask.subject, ask.note, ask.detail, place, buttons]));
  // Until the list shows the answer, the row is what it was: no second answer for what comes next.
  const [busy, setBusy] = useState(false);
  const mounted = useRef(true);
  const busyTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(
    () => () => {
      mounted.current = false;
      clearTimeout(busyTimer.current);
    },
    [],
  );
  const off = busy || !settled.ready;
  const answer = (f: () => Promise<unknown>) => {
    if (busy || !settled.passes()) return;
    setBusy(true);
    f().then(
      (sent) => {
        if (!mounted.current) return;
        clearTimeout(busyTimer.current);
        busyTimer.current = setTimeout(() => {
          if (mounted.current) setBusy(false);
        }, sent === false ? 0 : ANSWER_SHOWS_MS);
      },
      (e) => {
        if (!mounted.current) return;
        setBusy(false);
        oops((e as Error).message);
      },
    );
  };
  return (
    <Row m={m} c={c} named={named} boxed onPress={() => open(m, c)}>
      <CmdPreview text={ask.subject} style={[s.cmd, { backgroundColor: t.well, color: t.text }]} onLines={setLines} />
      {!!ask.note && (
        <Text numberOfLines={1} style={{ color: t.dim, fontSize: 13 }}>
          {ask.note}
        </Text>
      )}
      {/* While off, a tap here stops here: it does not fall through and open the conversation. */}
      <View style={s.act} onStartShouldSetResponder={() => off}>
        {buttons.map((b) =>
          b === 'allow' ? (
            <Btn key={b} primary label={tr('允许')} disabled={off} onPress={() => answer(() => approve(m.id, c, ask))} />
          ) : b === 'deny' ? (
            <Btn key={b} label={tr('拒绝')} disabled={off} onPress={() => answer(() => deny(m.id, c, ask))} />
          ) : (
            <Btn
              key={b}
              primary={b === 'whole'}
              label={b === 'whole' ? tr('看全文') : tr('详情')}
              onPress={() => router.push({ pathname: '/approve', params: { machine: m.id, terminal: c.id } })}
            />
          ),
        )}
      </View>
    </Row>
  );
}

type Settler = (m: Machine, c: Card, outcome: 'done' | 'deferred') => void;

function Swiped({ m, c, t, last, nth, named, boxed, onSettle }: Item & { t: Theme; last?: boolean; nth?: string; named: boolean; boxed?: boolean; onSettle: Settler }) {
  const can = supports(m, 'outcome') && !!c.session;
  const online = m.status === 'online';
  const buttons = online && Boolean(c.trust || c.update || c.approval);
  // Which card it is, where it sits and how tall: its buttons are somewhere else if any changes.
  // The count is known at once; the layout comes a moment later, and only native reports a move.
  const [laid, setLaid] = useState('');
  const place = `${nth}/${laid}`;
  const body = c.trust && online ? (
    <Row m={m} c={c} named={named} boxed onPress={() => open(m, c)}>
      <TrustAsk machine={m.id} card={c} can={supports(m, 'trust')} place={place} />
    </Row>
  ) : c.update && online ? (
    <Row m={m} c={c} named={named} boxed onPress={() => open(m, c)}>
      <UpdateAsk machine={m.id} card={c} can={supports(m, 'update')} place={place} />
    </Row>
  ) : c.approval && online ? <ApprovalRow m={m} c={c} t={t} place={place} named={named} /> : <Row m={m} c={c} last={last} named={named} boxed={boxed} onPress={() => open(m, c)} />;
  return (
    <View
      onLayout={(e) => {
        const { y, height } = e.nativeEvent.layout;
        if (buttons) setLaid(`${y}/${height}`);
      }}
    >
      {can ? (
        <Swipe
          left={{ label: tr('已处理'), color: t.okBg, fg: t.ok, run: () => onSettle(m, c, 'done') }}
          right={{ label: tr('稍后提醒'), color: t.waitBg, fg: t.wait, run: () => onSettle(m, c, 'deferred') }}
        >
          {body}
        </Swipe>
      ) : (
        body
      )}
    </View>
  );
}

function Offline({ m, t }: { m: Machine; t: Theme }) {
  const at = m.status === 'offline' || (m.status === 'syncing' && m.error) ? lastSnapshotAt(m.id) : undefined;
  return (
    <Pressable onPress={() => reconnect(m.id)} style={[s.offline, { borderColor: t.sep }]}>
      <View style={[s.dotSmall, { backgroundColor: m.status === 'refused' ? t.err : t.dim }]} />
      <Text style={{ color: t.text, fontSize: 13 }}>{m.name || tr('电脑')}</Text>
      {/* All of it: the reason ends with what to do, cut off on a real phone (11-16 walk). */}
      <Text style={{ color: m.status === 'refused' ? t.err : t.dim, fontSize: 13, flex: 1 }}>
        {m.status === 'connecting' ? tr('正在连接…') : m.status === 'syncing' && !m.error ? tr('正在同步会话…') : tr('{why} · 点这里重试', { why: m.error ?? tr('没连上') })}
        {at === undefined ? null : ` · ${tr('会话快照：{when}', { when: ago(at) })}`}
      </Text>
    </Pressable>
  );
}

/** How long 撤销 stays. */
const UNDO_MS = 7000;

const UNDO_WORDS = { done: tk('已标记「已处理」'), deferred: tk('一小时后再提醒你') } as const;

export default function Inbox() {
  const t = useTheme();
  const top = useTop();
  const { loaded, machines } = useHub();
  const unsent = useOutbox();
  const [showLater, setShowLater] = useState(false);
  const [showDone, setShowDone] = useState(false);
  // Nothing moves under a finger or a scroll: what changed shows when it lifts or settles.
  const hold = useHold();
  const held = hold.held();
  const [shownState, setShownState] = useState<{ machines: Machine[]; arranged: Arranged }>(() => ({
    machines,
    arranged: arrange(machines, []),
  }));
  useEffect(() => {
    if (!held && shownState.machines !== machines) {
      setShownState((prev) =>
        prev.machines === machines ? prev : { machines, arranged: arrange(machines, prev.arranged.pins) },
      );
    }
  }, [held, machines, shownState.machines]);
  const shown = shownState.arranged;
  const view = useInboxView();
  const shelf = useMemo(() => shelve(shown, view.space), [shown, view.space]);
  const { pinned, ahead, review, running, behind, cached, later, done } = shelf;
  const named = namesComputer(machines);
  const line = connectionLine(machines);
  const now = pulse(shelf);
  const away = elsewhereLine(shelf);
  const offline = offlineRows(machines);
  const runningOpen = view.running !== false;
  const [allRunning, setAllRunning] = useState(false);
  // The header floats over the list; until it is measured, roughly its height on a phone.
  const [headerH, setHeaderH] = useState(top + 112);
  const blurTarget = useRef<ComponentRef<typeof View> | null>(null);
  const [undo, setUndo] = useState<{ text: string; back: () => void } | null>(null);
  const undoTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const mounted = useRef(true);
  useEffect(
    () => () => {
      mounted.current = false;
      clearTimeout(undoTimer.current);
    },
    [],
  );
  const onSettle: Settler = (m, c, outcome) => {
    const next = outcome === 'done' ? 'Completed' : SNOOZE;
    settle(m.id, c, next).then((receipt) => {
      if (!receipt || !mounted.current) return;
      clearTimeout(undoTimer.current);
      setUndo({ text: tr(UNDO_WORDS[outcome]), back: () => run(settle(m.id, { ...c, outcome_seen: receipt.after, outcome_version: receipt.version }, receipt.before)) });
      undoTimer.current = setTimeout(() => {
        if (mounted.current) setUndo(null);
      }, UNDO_MS);
    }, (e) => {
      if (mounted.current) oops((e as Error).message);
    });
  };
  const where = (id: string, terminal: string) => {
    const m = machines.find((x) => x.id === id);
    const c = m?.cards.find((x) => x.id === terminal);
    return { m, c };
  };

  // The list as one flat array, so the labels that stick are counted where ScrollView counts
  // them (it flattens its children and drops what is false).
  const nodes: ReactElement[] = [];
  const sticky: number[] = [];
  const stick = (key: string, el: ReactElement) => {
    // The web build sticks with CSS and ignores StickyHeaderComponent, so the label says where.
    if (Platform.OS !== 'web') sticky.push(nodes.length);
    nodes.push(
      <View key={key} style={[{ backgroundColor: t.bg }, Platform.OS === 'web' && ({ position: 'sticky', top: headerH, zIndex: 10 } as never)]}>
        {el}
      </View>,
    );
  };
  if (loaded && machines.length === 0)
    nodes.push(
      <View key="empty" style={s.empty}>
        <Text style={[s.emptyTitle, { color: t.text }]}>{tr('还没有配对电脑')}</Text>
        <Text style={[s.emptyText, { color: t.dim }]}>{tr('在电脑的 Fibo 里点标题栏的手机按钮，选「配对新手机…」，再用这里扫码。')}</Text>
        <View style={{ alignSelf: 'stretch' }}>
          <Wide label={tr('扫码配对')} onPress={() => router.push('/pair')} />
        </View>
      </View>,
    );
  // What asks you first: a computer coming and going, or a group opening, pushes nothing you could tap.
  pinned.forEach((i, n) => nodes.push(<Swiped key={itemKey(i)} m={i.m} c={i.c} t={t} nth={String(n)} named={named} boxed onSettle={onSettle} />));
  offline.forEach((m) => nodes.push(<Offline key={m.id} m={m} t={t} />));
  if (away)
    nodes.push(
      <Pressable key="elsewhere" accessibilityRole="button" onPress={() => setInboxView({ space: null })} style={({ pressed }) => [s.elsewhere, { borderColor: t.sep }, pressed && { backgroundColor: t.well }]}>
        <Text style={{ fontSize: 14, flex: 1 }} numberOfLines={1}>
          {!!away.asks && <Text style={{ color: t.wait }}>{away.asks}</Text>}
          {!!away.runs && <Text style={{ color: t.dim }}>{away.runs}</Text>}
        </Text>
        <Text style={{ fontSize: 13, color: t.dim }}>{tr('看全部')}</Text>
      </Pressable>,
    );
  ahead.forEach((i) => nodes.push(<Swiped key={itemKey(i)} m={i.m} c={i.c} t={t} named={named} onSettle={onSettle} />));
  // 等你验收 above 在跑: it wants you to look, 在跑 wants nothing (2026-11-08, docs/decisions/2026-11-08-review-above-running.md).
  if (review.length > 0) {
    stick('g-review', <Group label={foldLabel(review)} color={statusColor(review[0].c, t)} open={view.review} onPress={() => setInboxView({ review: !view.review })} />);
    if (view.review) review.forEach((i) => nodes.push(<Swiped key={itemKey(i)} m={i.m} c={i.c} t={t} named={named} onSettle={onSettle} />));
  }
  if (running.length > 0) {
    stick('g-running', <Group label={foldLabel(running)} color={statusColor(running[0].c, t)} open={runningOpen} onPress={() => setInboxView({ running: !runningOpen })} />);
    if (runningOpen) runningShown(running, allRunning).forEach((i) => nodes.push(<Swiped key={itemKey(i)} m={i.m} c={i.c} t={t} named={named} onSettle={onSettle} />));
    if (runningOpen && !allRunning && running.length > runningShown(running, false).length)
      nodes.push(
        <Pressable key="more-running" accessibilityRole="button" onPress={() => setAllRunning(true)} style={({ pressed }) => [s.more, { borderColor: t.sep }, pressed && { backgroundColor: t.well }]}>
          <Text style={{ fontSize: 14, color: t.dim }}>{tr('看全部 {n} 个', { n: running.length })}</Text>
        </Pressable>,
      );
  }
  if (behind.length > 0) stick('g-rest', <Group label={restLabel(behind)} />);
  behind.forEach((i) => nodes.push(<Swiped key={itemKey(i)} m={i.m} c={i.c} t={t} named={named} onSettle={onSettle} />));
  if (cached.length > 0) stick('g-cached', <Group label={tr('上次快照 · {n}', { n: cached.length })} />);
  cached.forEach((i) => nodes.push(<Row key={itemKey(i)} m={i.m} c={i.c} named={named} onPress={() => open(i.m, i.c)} />));
  if (loaded && machines.some((m) => m.status === 'online') && shelf.empty)
    nodes.push(
      <Text key="nothing" style={[s.emptyText, { color: t.dim, paddingVertical: 24 }]}>
        {shelf.filter === null ? tr('没有要处理的事') : tr('这个空间没有要处理的事')}
      </Text>,
    );
  if (unsent.length > 0) stick('g-unsent', <Group label={tr('未发送')} />);
  unsent.forEach((u, i) => {
    const { m, c } = where(u.machine, u.terminal);
    const space = m && c ? spaceName(m, c) : '';
    nodes.push(
      <Swipe key={u.id} left={{ label: tr('删除'), color: t.errBg, fg: t.err, run: () => drop(u.id).catch(() => oops(tr('未能删除待发送消息，请重试'))) }}>
        <Pressable
          onPress={() => router.push({ pathname: '/chat', params: { machine: u.machine, terminal: u.terminal } })}
          style={[s.unsent, { borderColor: t.sep, backgroundColor: t.bg }, i === unsent.length - 1 && { borderBottomWidth: 0 }]}
        >
          <View style={rowStyles.l1}>
            <SpaceMark name={space || '?'} id={c?.space || space || u.machine} />
            <Text numberOfLines={1} style={[rowStyles.where, { color: t.dim }]}>
              {[space, m?.name].filter(Boolean).join(' · ') || tr('电脑')}
            </Text>
            <Text style={[rowStyles.state, { color: u.error ? t.err : t.dim }]}>{u.error ? tr('没发出去') : tr('重连后发送')}</Text>
          </View>
          <Text numberOfLines={2} style={[rowStyles.title, { color: t.dim }]}>
            {u.text}
          </Text>
          {!!u.error && <Text style={{ color: t.err, fontSize: 12 }}>{u.error}</Text>}
        </Pressable>
      </Swipe>,
    );
  });
  if (later.length > 0) {
    stick('g-later', <Group label={tr('稍后提醒 · {n}', { n: later.length })} open={showLater} onPress={() => setShowLater(!showLater)} />);
    if (showLater)
      later.forEach(({ m, c }) =>
        nodes.push(
          <Swipe key={`${m.id}/${c.id}`} left={{ label: tr('已处理'), color: t.okBg, fg: t.ok, run: () => onSettle(m, c, 'done') }}>
            <Row m={m} c={c} named={named} dim right={{ text: tr('稍后提醒') }} onPress={() => open(m, c)} />
          </Swipe>,
        ),
      );
  }
  if (done.length > 0) {
    stick('g-done', <Group label={tr('已处理 · {n}', { n: done.length })} open={showDone} onPress={() => setShowDone(!showDone)} />);
    if (showDone)
      done.forEach(({ m, c }) =>
        nodes.push(
          <Swipe key={`${m.id}/${c.id}`} right={{ label: tr('放回收件箱'), color: t.well, fg: t.text, run: () => run(settle(m.id, c, 'Open')) }}>
            <Row m={m} c={c} named={named} dim right={{ text: tr('已处理') }} onPress={() => open(m, c)} />
          </Swipe>,
        ),
      );
  }
  nodes.push(<QuietSpaces key="quiet" machines={machines} open={view.quiet} onToggle={() => setInboxView({ quiet: !view.quiet })} named={named} />);

  return (
    <View style={{ flex: 1, backgroundColor: t.bg }}>
      <View style={{ flex: 1 }} {...hold.touch}>
        <BlurTargetView ref={blurTarget} style={{ flex: 1, backgroundColor: t.bg }}>
          <StickyOffset value={headerH}>
            <ScrollView
              contentContainerStyle={{ paddingTop: headerH + 4, paddingBottom: undo ? 72 : 16 }}
              scrollIndicatorInsets={{ top: headerH }}
              onScroll={hold.onScroll}
              scrollEventThrottle={32}
              keyboardShouldPersistTaps="handled"
              stickyHeaderIndices={sticky}
              StickyHeaderComponent={StickyBelow as never}
            >
              {nodes}
            </ScrollView>
          </StickyOffset>
        </BlurTargetView>
        {/* Over the list, after it: a blur drawn before the list it blurs does not update. */}
        <View style={s.float} onLayout={(e) => setHeaderH(Math.round(e.nativeEvent.layout.height))}>
          <BlurTop target={blurTarget} height={headerH} />
          <View style={[s.hd, { paddingTop: top + 9 }]}>
            <View style={{ flex: 1, minWidth: 0 }}>
              <FiboTitle color={t.text} />
              {/* A computer away or refused says so here; otherwise the line says what is going on. */}
              {machines.length > 0 && (line.alert || machines.some((m) => m.status !== 'online')) ? (
                <Pressable accessibilityRole="button" hitSlop={8} onPress={() => router.push('/me')} style={s.line}>
                  <View style={[s.dotSmall, { backgroundColor: machines.some((m) => m.status === 'online') ? t.ok : t.dim }]} />
                  <Text numberOfLines={1} style={{ fontSize: 13, color: line.alert ? t.err : t.dim, flexShrink: 1 }}>
                    {line.text}
                  </Text>
                </Pressable>
              ) : machines.length > 0 ? (
                <View style={s.line}>
                  <View style={[s.dotSmall, { backgroundColor: now.urgent ? t.wait : t.ok }]} />
                  <Text numberOfLines={1} style={{ fontSize: 13, color: now.urgent ? t.wait : t.dim, flexShrink: 1 }}>
                    {now.text}
                  </Text>
                </View>
              ) : null}
            </View>
            <Round icon="search" label={tr('搜索')} onPress={() => router.push('/search')} />
            <Round icon="plus" label={tr('新会话')} onPress={() => newTask(machines, shelf.filter)} />
          </View>
          <SpaceChips chips={shelf.chips} filter={shelf.filter} onPick={(space) => setInboxView({ space })} />
        </View>
        {undo && (
          <View style={[s.undo, { backgroundColor: t.act }]}>
            <Text numberOfLines={1} style={{ fontSize: 14, color: t.onAct, flexShrink: 1 }}>
              {undo.text}
            </Text>
            <Pressable
              accessibilityRole="button"
              hitSlop={8}
              onPress={() => {
                undo.back();
                clearTimeout(undoTimer.current);
                setUndo(null);
              }}
              style={s.undoGo}
            >
              <Text style={{ fontSize: 14, fontWeight: '600', color: t.onAct }}>{tr('撤销')}</Text>
            </Pressable>
          </View>
        )}
      </View>
      <TabBar on="home" />
    </View>
  );
}

/** 新会话 from a space shown alone goes in that space: the chip was the choice already. */
function newTask(machines: Machine[], filter: string | null) {
  const d = getDraft();
  const at = chipSpace(machines, filter, d.machine);
  const device = machines.find((m) => m.id === at?.machine)?.link.device;
  if (at && device && (at.space !== d.space || at.machine !== d.machine || device !== d.device)) {
    setDraft({ machine: at.machine, device, space: at.space, cwd: at.cwd, about: undefined, resume: undefined });
  }
  router.push('/new');
}

const s = StyleSheet.create({
  float: { position: 'absolute', top: 0, left: 0, right: 0 },
  hd: { flexDirection: 'row', alignItems: 'center', paddingHorizontal: 18, paddingBottom: 10, gap: 8 },
  elsewhere: { flexDirection: 'row', alignItems: 'center', gap: 10, minHeight: 44, paddingHorizontal: 18, borderBottomWidth: 1 },
  line: { flexDirection: 'row', alignItems: 'center', gap: 6, marginTop: 2 },
  more: { minHeight: 44, alignItems: 'center', justifyContent: 'center', borderBottomWidth: 1 },
  undo: { position: 'absolute', left: 12, right: 12, bottom: 8, minHeight: 48, borderRadius: 12, flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: 10, paddingLeft: 14, paddingRight: 4 },
  undoGo: { minHeight: 44, minWidth: 64, alignItems: 'center', justifyContent: 'center' },
  cmd: { fontFamily: mono, fontSize: 13, borderRadius: 10, paddingVertical: 9, paddingHorizontal: 11, marginTop: 6, overflow: 'hidden' },
  act: { flexDirection: 'row', gap: 8, marginTop: 8 },
  offline: { flexDirection: 'row', alignItems: 'center', gap: 8, paddingHorizontal: 18, paddingVertical: 10, borderBottomWidth: 1 },
  dotSmall: { width: 8, height: 8, borderRadius: 4 },
  unsent: { gap: 3, paddingVertical: 12, paddingHorizontal: 18, borderBottomWidth: 1 },
  empty: { alignItems: 'center', gap: 12, paddingTop: 80, paddingHorizontal: 24 },
  emptyTitle: { fontSize: 18, fontWeight: TITLE_WEIGHT },
  emptyText: { fontSize: 14, textAlign: 'center', lineHeight: 20 },
});
