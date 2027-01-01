// The home screen: every paired computer's conversations, what needs you first as cards you can
// answer here. What runs and what waits to be checked fold under them, so none of it pushes the
// other off the screen. Swipe left for 标记完成, right for 稍后提醒, with a moment to undo. What you
// wrote while a computer was away waits under 「未发送」. Chips under the title show one space
// alone; spaces put aside on the computer are named at the foot, each can be taken back.
import { router } from 'expo-router';
import { type ComponentRef, createContext, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { FlatList, type LayoutChangeEvent, type ListRenderItemInfo, Platform, Pressable, StyleSheet, Text, View, type ViewProps } from 'react-native';
import { BlurTargetView } from 'expo-blur';
import { approve, canAnswer, canMarkDone, canSettle, deny, oops, settle } from '@/actions';
import { tr } from '@/i18n';
import { type HubState, type Machine, lastSnapshotAt, reconnect, supports } from '@/remote/hub';
import { useHubSelector } from '@/remote/selectors';
import { usePush } from '@/push/provider';
import { deferredWords } from '@/push/reminder';
import { SNOOZE } from '@/remote/outcome';
import { approvalScope } from '@/remote/agentControl';
import { useAsk } from '@/remote/useAsk';
import { setInboxView, useInboxView } from '@/store/inboxView';
import { drop, useOutbox } from '@/store/outbox';
import { settings } from '@/store/settings';
import { rowAnswers } from '@/ui/answers';
import { BlurTop } from '@/ui/blurtop';
import { CmdPreview } from '@/ui/cmdpreview';
import { CompletionButton } from '@/ui/completion';
import { cardTitle } from '@/ui/format';
import { sameHomeHub } from '@/ui/homeHub';
import { type HomeRow, buildHomeRows, homeRowKey } from '@/ui/homeRows';
import { SpaceMark } from '@/ui/icons';
import { Btn, Group, Round, TITLE_WEIGHT, Wide, guardRowPress, mono, useTop } from '@/ui/kit';
import { QuietSpaces } from '@/ui/quietspaces';
import { Row, rowStyles, spaceName } from '@/ui/row';
import { SpaceChips } from '@/ui/spacechips';
import { StickyBelow, StickyOffset } from '@/ui/sticky';
import { chipSpace } from '@/ui/spaces';
import { FiboTitle } from '@/ui/fibomark';
import { getDraft, setDraft } from '@/store/draft';
import { type Arranged, type Item, type CardCells, arrange, cardPlace, connectionLine, foldLabel, measureCards, namesComputer, pulse, restLabel, shelve } from '@/ui/inbox';
import { type Shown, chatParams } from '@/ui/others';
import { TabBar } from '@/ui/tabs';
import { statusColor } from '@/ui/status';
import { Swipe, justSwiped } from '@/ui/swipe';
import { TrustAsk } from '@/ui/trust';
import { HooksAsk } from '@/ui/hooksAsk';
import { UpdateAsk } from '@/ui/update';
import { ago, type Theme, useTheme } from '@/ui/theme';
import { useHold, useSettled } from '@/ui/useHold';
import { Warnings } from '@/ui/warnings';

const open = (m: Machine, c: Shown) => {
  if (!justSwiped()) router.push({ pathname: '/chat', params: chatParams(m.id, c) });
};

/** Long enough for the refresh an answer asks for to come back. */
const ANSWER_SHOWS_MS = 1000;

function run(p: Promise<unknown>) {
  p.catch((e) => oops((e as Error).message));
}

const selectHomeHub = (state: HubState): HubState => state;

const CardPlace = createContext('');
const PinnedCells = createContext<CardCells | null>(null);
type HomeCellProps = Pick<ViewProps, 'children' | 'onFocusCapture' | 'onLayout' | 'style'> & { item: HomeRow };

function HomeCell({ item, style, children, onLayout, onFocusCapture }: HomeCellProps) {
  const offset = useContext(StickyOffset);
  const [layout, setLayout] = useState('');
  const cells = useContext(PinnedCells);
  const index = item.kind === 'pinned' ? item.index : -1;
  const attach = useCallback((node: ComponentRef<typeof View> | null) => {
    if (node) cells?.set(index, { node, setLayout });
    else cells?.delete(index);
  }, [index, cells]);
  // Measure the list cell. A sibling wrapping above moves it, but not the row inside it.
  if (item.kind === 'pinned') {
    const measure = (event: LayoutChangeEvent) => {
      if (Platform.OS === 'web' && cells) measureCards(cells, item.index);
      else {
        const { y, width, height } = event.nativeEvent.layout;
        setLayout(`${Math.round(y)}/${Math.round(width)}/${Math.round(height)}`);
      }
      onLayout?.(event);
    };
    return (
      <View ref={attach} onLayout={measure} onFocusCapture={onFocusCapture} style={style}>
        <CardPlace value={cardPlace(offset, item.index, layout)}>{children}</CardPlace>
      </View>
    );
  }
  // Web ignores StickyHeaderComponent. Stick its group cells below the floating header.
  const stickyStyle = Platform.OS === 'web' && item.kind === 'group'
    ? ({ position: 'sticky', top: offset, zIndex: 10 } as never)
    : undefined;
  return (
    <View onLayout={onLayout} onFocusCapture={onFocusCapture} style={[style, stickyStyle]}>
      {children}
    </View>
  );
}

// What the row's buttons answer: a new command, or the row moving, and a tap waits again.
function ApprovalRow({ m, c, t, place, named }: Item & { t: Theme; place: string; named: boolean }) {
  const online = m.status === 'online';
  const ask = useAsk(m.id, c, online, m.link.device);
  const can = canAnswer(m, c, ask);
  const [lines, setLines] = useState<number | null>(null);
  const buttons = rowAnswers(ask, lines, can);
  // A change from 看全文 to 允许 is a new button under the finger: the wait starts again.
  const settled = useSettled(JSON.stringify([ask.device, ...approvalScope(c), ask.subject, ask.note, ask.detail, place, buttons]));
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
      <View style={s.act} {...guardRowPress(off)}>
        {buttons.map((b) =>
          b === 'allow' ? (
            <Btn tall key={b} primary label={tr('允许')} disabled={off} onPress={() => answer(() => approve(m.id, c, ask))} />
          ) : b === 'deny' ? (
            <Btn tall key={b} label={tr('拒绝')} disabled={off} onPress={() => answer(() => deny(m.id, c, ask))} />
          ) : (
            <Btn
              tall
              key={b}
              primary={b === 'whole'}
              disabled={can && !settled.ready}
              label={b === 'whole' ? tr('看全文') : tr('详情')}
              onPress={() => router.push({ pathname: '/approve', params: { machine: m.id, terminal: c.id } })}
            />
          ),
        )}
      </View>
    </Row>
  );
}

type Settler = (m: Machine, c: Shown, outcome: 'done' | 'deferred') => Promise<void>;

function completion({ m, c }: Item, onSettle: Settler) {
  // On a row, the button is for what waits on your word; the rest is swiped, or marked inside.
  return (c.status === 'review' || c.status === 'deferred') && canMarkDone(m, c) && (
    <CompletionButton title={cardTitle(c)} onPress={async () => {
      if (!justSwiped()) await onSettle(m, c, 'done');
    }} />
  );
}

function Swiped({ m, c, t, last, named, boxed, onSettle }: Item & { t: Theme; last?: boolean; named: boolean; boxed?: boolean; onSettle: Settler }) {
  const can = canMarkDone(m, c);
  const online = m.status === 'online';
  const place = useContext(CardPlace);
  const body = c.trust && online ? (
    <Row m={m} c={c} named={named} boxed onPress={() => open(m, c)}>
      <TrustAsk machine={m.id} device={m.link.device} card={c} can={supports(m, 'trust')} place={place} />
    </Row>
  ) : c.update && online ? (
    <Row m={m} c={c} named={named} boxed onPress={() => open(m, c)}>
      <UpdateAsk machine={m.id} device={m.link.device} card={c} can={supports(m, 'update')} place={place} />
    </Row>
  ) : c.hooks && online ? (
    <Row m={m} c={c} named={named} boxed onPress={() => open(m, c)}>
      <HooksAsk machine={m.id} device={m.link.device} card={c} can={supports(m, 'hooks')} place={place} />
    </Row>
  ) : c.approval && online ? <ApprovalRow m={m} c={c} t={t} place={place} named={named} /> : (
    <Row m={m} c={c} last={last} named={named} boxed={boxed} onPress={() => open(m, c)} action={completion({ m, c }, onSettle)} />
  );
  if (!can) return body;
  return (
    <Swipe
      left={{ label: tr('标记完成'), color: t.okBg, fg: t.ok, run: () => onSettle(m, c, 'done') }}
      // An ended one does not come back in an hour: nothing would put it before you again.
      right={c.other === 'ended' ? undefined : { label: tr('稍后提醒'), color: t.waitBg, fg: t.wait, run: () => onSettle(m, c, 'deferred') }}
    >
      {body}
    </Swipe>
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

export default function Inbox() {
  const t = useTheme();
  const top = useTop();
  const { loaded, machines } = useHubSelector(selectHomeHub, sameHomeHub);
  const unsent = useOutbox();
  const [showLater, setShowLater] = useState(false);
  const [showDone, setShowDone] = useState(false);
  const [showEnded, setShowEnded] = useState(false);
  const [showExternal, setShowExternal] = useState(false);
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
  const named = namesComputer(machines);
  const line = connectionLine(machines);
  const now = pulse(shelf);
  const runningOpen = view.running !== false;
  const [allRunning, setAllRunning] = useState(false);
  // The header floats over the list; until it is measured, roughly its height on a phone.
  const [headerH, setHeaderH] = useState(top + 112);
  const cells = useMemo<CardCells>(() => new Map(), []);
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
  // Read when a swipe lands: it must not redraw the list, whose rows hold `onSettle`.
  const alerts = usePush();
  const push = useRef(alerts);
  push.current = alerts;
  const onSettle: Settler = useCallback((m, c, outcome) => {
    const next = outcome === 'done' ? 'Completed' : SNOOZE;
    return settle(m, c, next).then((receipt) => {
      if (!receipt || !mounted.current) return;
      clearTimeout(undoTimer.current);
      const text = outcome === 'done' ? tr('已标记完成') : deferredWords(m, push.current.status(m), settings.get().notify, !c.other);
      setUndo({ text, back: () => run(settle(m, { ...c, outcome_seen: receipt.after, outcome_version: receipt.version }, receipt.before)) });
      undoTimer.current = setTimeout(() => {
        if (mounted.current) setUndo(null);
      }, UNDO_MS);
    }, (e) => {
      if (mounted.current) oops((e as Error).message);
    });
  }, []);

  const { rows, stickyIndices } = useMemo(
    () =>
      buildHomeRows({
        loaded,
        machines,
        shelf,
        unsent,
        reviewOpen: view.review,
        runningOpen,
        allRunning,
        laterOpen: showLater,
        doneOpen: showDone,
        endedOpen: showEnded,
        externalOpen: showExternal,
      }),
    [loaded, machines, shelf, unsent, view.review, runningOpen, allRunning, showLater, showDone, showEnded, showExternal],
  );

  // A layout event can arrive after the moved buttons have already painted.
  useLayoutEffect(() => {
    measureCards(cells, 0);
  }, [cells, rows, headerH]);

  const renderRow = useCallback(
    ({ item: row }: ListRenderItemInfo<HomeRow>) => {
      switch (row.kind) {
        case 'empty':
          return (
            <View style={s.empty}>
              <Text style={[s.emptyTitle, { color: t.text }]}>{tr('还没有配对电脑')}</Text>
              <Text style={[s.emptyText, { color: t.dim }]}>{tr('在电脑的 Fibo 里点标题栏的手机按钮，选「配对新手机…」，再用这里扫码。')}</Text>
              <View style={{ alignSelf: 'stretch' }}>
                <Wide label={tr('扫码配对')} onPress={() => router.push('/pair')} />
              </View>
            </View>
          );
        case 'pinned':
          return <Swiped m={row.item.m} c={row.item.c} t={t} named={named} boxed onSettle={onSettle} />;
        case 'offline':
          return <Offline m={row.machine} t={t} />;
        case 'warning':
          return <View style={s.warning}><Warnings m={row.machine} named={named} /></View>;
        case 'elsewhere':
          return (
            <Pressable
              accessibilityRole="button"
              onPress={() => setInboxView({ space: null })}
              style={({ pressed }) => [s.elsewhere, { borderColor: t.sep }, pressed && { backgroundColor: t.well }]}
            >
              <Text style={{ fontSize: 14, flex: 1 }} numberOfLines={1}>
                {!!row.asks && <Text style={{ color: t.wait }}>{row.asks}</Text>}
                {!!row.runs && <Text style={{ color: t.dim }}>{row.runs}</Text>}
              </Text>
              <Text style={{ fontSize: 13, color: t.dim }}>{tr('看全部')}</Text>
            </Pressable>
          );
        case 'ahead':
        case 'review':
        case 'running':
        case 'behind':
        case 'ended':
          return <Swiped m={row.item.m} c={row.item.c} t={t} named={named} onSettle={onSettle} />;
        case 'group': {
          let label: string;
          let color: string | undefined;
          let onPress: (() => void) | undefined;
          switch (row.group) {
            case 'review':
              label = foldLabel(row.items ?? []);
              color = row.items?.[0] ? statusColor(row.items[0].c, t) : undefined;
              onPress = () => setInboxView({ review: !view.review });
              break;
            case 'running':
              label = foldLabel(row.items ?? []);
              color = row.items?.[0] ? statusColor(row.items[0].c, t) : undefined;
              onPress = () => setInboxView({ running: !runningOpen });
              break;
            case 'behind':
              label = restLabel(row.items ?? []);
              break;
            case 'cached':
              label = tr('上次快照 · {n}', { n: row.count });
              break;
            case 'unsent':
              label = tr('未发送');
              break;
            case 'later':
              label = tr('稍后提醒 · {n}', { n: row.count });
              onPress = () => setShowLater((openNow) => !openNow);
              break;
            case 'done':
              label = `${tr('已标记完成')} · ${row.count}`;
              onPress = () => setShowDone((openNow) => !openNow);
              break;
            case 'ended':
              label = tr('已结束 · {n}', { n: row.count });
              onPress = () => setShowEnded((openNow) => !openNow);
              break;
            case 'external':
              label = tr('在别的终端程序里 · {n}', { n: row.count });
              onPress = () => setShowExternal((openNow) => !openNow);
              break;
          }
          return (
            <View style={{ backgroundColor: t.bg }}>
              <Group label={label} color={color} open={row.open} onPress={onPress} />
            </View>
          );
        }
        case 'more-running':
          return (
            <Pressable
              accessibilityRole="button"
              onPress={() => setAllRunning(true)}
              style={({ pressed }) => [s.more, { borderColor: t.sep }, pressed && { backgroundColor: t.well }]}
            >
              <Text style={{ fontSize: 14, color: t.dim, textAlign: 'center' }}>{tr('看全部 {n} 个', { n: row.count })}</Text>
            </Pressable>
          );
        case 'more-ended':
          return <Text style={[s.emptyText, { color: t.dim, paddingVertical: 12 }]}>{tr('还有 {n} 个会话，在电脑上看', { n: row.count })}</Text>;
        case 'cached':
          return <Row m={row.item.m} c={row.item.c} named={named} onPress={() => open(row.item.m, row.item.c)} />;
        case 'nothing':
          return (
            <Text style={[s.emptyText, { color: t.dim, paddingVertical: 24 }]}>
              {row.filtered ? tr('这个空间没有要处理的事') : tr('没有要处理的事')}
            </Text>
          );
        case 'unsent': {
          const u = row.unsent;
          const m = machines.find((x) => x.id === u.machine);
          const c = m?.cards.find((x) => x.id === u.terminal);
          const space = m && c ? spaceName(m, c) : '';
          return (
            <Swipe left={{ label: tr('删除'), color: t.errBg, fg: t.err, run: () => drop(u.id).catch(() => oops(tr('未能删除待发送消息，请重试'))) }}>
              <Pressable
                onPress={() => router.push({ pathname: '/chat', params: { machine: u.machine, terminal: u.terminal } })}
                style={[s.unsent, { borderColor: t.sep, backgroundColor: t.bg }, row.last && { borderBottomWidth: 0 }]}
              >
                <View style={rowStyles.l1}>
                  <SpaceMark name={space || '?'} id={c?.space || space || u.machine} />
                  <View style={rowStyles.fields}>
                    <Text numberOfLines={1} style={[rowStyles.where, { color: t.dim }]}>
                      {[space, m?.name].filter(Boolean).join(' · ') || tr('电脑')}
                    </Text>
                    <Text style={[rowStyles.state, { color: u.error ? t.err : t.dim }]}>{u.error ? tr('没发出去') : tr('重连后发送')}</Text>
                  </View>
                </View>
                <Text numberOfLines={2} style={[rowStyles.title, { color: t.dim }]}>
                  {u.text}
                </Text>
                {!!u.error && <Text style={{ color: t.err, fontSize: 12 }}>{u.error}</Text>}
              </Pressable>
            </Swipe>
          );
        }
        case 'later':
        case 'done': {
          const { m, c } = row.item;
          const later = row.kind === 'later';
          const body = (
            <Row m={m} c={c} named={named} dim right={{ text: later ? tr('稍后提醒') : tr('已标记完成') }}
              onPress={() => open(m, c)} action={later && completion(row.item, onSettle)} />
          );
          if (!(later ? canMarkDone(m, c) : canSettle(m, c))) return body;
          return later ? (
            <Swipe left={{ label: tr('标记完成'), color: t.okBg, fg: t.ok, run: () => onSettle(m, c, 'done') }}>{body}</Swipe>
          ) : (
            <Swipe right={{ label: tr('放回收件箱'), color: t.well, fg: t.text, run: () => run(settle(m, c, 'Open')) }}>{body}</Swipe>
          );
        }
        case 'quiet':
          return <QuietSpaces machines={machines} open={view.quiet} onToggle={() => setInboxView({ quiet: !view.quiet })} named={named} />;
      }
    },
    [machines, named, onSettle, runningOpen, t, view.quiet, view.review],
  );

  return (
    <View style={{ flex: 1, backgroundColor: t.bg }}>
      <View style={{ flex: 1 }} {...hold.touch}>
        <BlurTargetView ref={blurTarget} style={{ flex: 1, backgroundColor: t.bg }}>
          <StickyOffset value={headerH}>
            <PinnedCells value={cells}>
              <FlatList
                data={rows}
                keyExtractor={homeRowKey}
                renderItem={renderRow}
                // Android disables clipping for sticky headers. Keep it off while
                // empty too, so the first group never swaps out detached rows.
                removeClippedSubviews={Platform.OS === 'android' ? false : undefined}
                contentContainerStyle={{ paddingTop: headerH + 4, paddingBottom: undo ? 72 : 16 }}
                scrollIndicatorInsets={{ top: headerH }}
                onScroll={hold.onScroll}
                scrollEventThrottle={32}
                keyboardShouldPersistTaps="handled"
                stickyHeaderIndices={Platform.OS === 'web' ? undefined : stickyIndices}
                StickyHeaderComponent={Platform.OS === 'web' ? undefined : (StickyBelow as never)}
                CellRendererComponent={HomeCell}
                initialNumToRender={16}
                maxToRenderPerBatch={12}
                windowSize={7}
              />
            </PinnedCells>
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
                  <Text numberOfLines={2} style={{ fontSize: 13, color: line.alert ? t.err : t.dim, flex: 1 }}>
                    {line.text}
                  </Text>
                </Pressable>
              ) : machines.length > 0 ? (
                <View style={s.line}>
                  <View style={[s.dotSmall, { backgroundColor: now.urgent ? t.wait : t.ok }]} />
                  <Text style={{ fontSize: 13, color: now.urgent ? t.wait : t.dim, flex: 1 }}>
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
  more: { minHeight: 44, justifyContent: 'center', borderBottomWidth: 1 },
  undo: { position: 'absolute', left: 12, right: 12, bottom: 8, minHeight: 48, borderRadius: 12, flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: 10, paddingLeft: 14, paddingRight: 4 },
  undoGo: { minHeight: 44, minWidth: 64, alignItems: 'center', justifyContent: 'center' },
  cmd: { fontFamily: mono, fontSize: 13, borderRadius: 10, paddingVertical: 9, paddingHorizontal: 11, marginTop: 6, overflow: 'hidden' },
  act: { flexDirection: 'row', gap: 8, marginTop: 8 },
  offline: { flexDirection: 'row', alignItems: 'center', gap: 8, paddingHorizontal: 18, paddingVertical: 10, borderBottomWidth: 1 },
  warning: { paddingHorizontal: 12, paddingVertical: 8 },
  dotSmall: { width: 8, height: 8, borderRadius: 4 },
  unsent: { gap: 3, paddingVertical: 12, paddingHorizontal: 18, borderBottomWidth: 1 },
  empty: { alignItems: 'center', gap: 12, paddingTop: 80, paddingHorizontal: 24 },
  emptyTitle: { fontSize: 18, fontWeight: TITLE_WEIGHT },
  emptyText: { fontSize: 14, textAlign: 'center', lineHeight: 20 },
});
