// What changed, in two parts: 这一轮 is what the conversation did this turn, from its log, so
// committed and outside Git too; 未提交 is the work tree where it runs. One card per file,
// ticked 看过 on this phone, and a summary card with 要求修改 (a sentence to the Agent) and, for
// what is uncommitted, 让它提交 (「提交吧」). An older computer has only the second. A phone
// paired as 只看 or 能答审批 gets `summary` and no parts: what this turn changed, names and
// counts only (the computer runs no git for it).
import { useIsFocused, useLocalSearchParams } from 'expo-router';
import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, FlatList, type ListRenderItemInfo, Pressable, ScrollView, StyleSheet, Text, View } from 'react-native';
import { oops } from '@/actions';
import { type ChangesTab, type Diff, type DiffFile, fromEarlier, openChanges } from '@/remote/changes';
import { sendToConversation } from '@/remote/sendMessage';
import { type HubState, NOT_YET, type Phase, getMachine, remote, supports } from '@/remote/hub';
import { shallowEqual, useHubSelector } from '@/remote/selectors';
import { useReviewed } from '@/store/reviewed';
import { Icon } from '@/ui/icons';
import { Btn, Nav, Notice, TITLE_WEIGHT, mono, useBottom } from '@/ui/kit';
import { PartTabs } from '@/ui/parttabs';
import { checkLine, diffLines, diffWords, patchNotice, turnWords } from '@/ui/parse';
import { SayDialog } from '@/ui/sheets';
import { tilde } from '@/ui/status';
import { type Theme, clock, useTheme } from '@/ui/theme';
import { notUi, tr } from '@/i18n';

/** What is on screen, and the conversation it was read for. */
type Shown = Diff & { tab: ChangesTab; session: string | null };

const diffFileKey = (file: DiffFile) => file.path;

const FileCard = memo(function FileCard({
  f,
  t,
  seen,
  onTick,
  open,
  onOpen,
  names,
}: {
  f: DiffFile;
  t: Theme;
  seen: boolean;
  onTick: (file: DiffFile) => void;
  open: boolean;
  onOpen: (path: string) => void;
  names: boolean;
}) {
  // Names only: nothing to open.
  const expanded = open && !names;
  const lines = useMemo(() => (expanded ? diffLines(f.patch) : []), [expanded, f.patch]);
  // The computer's words for a file say more than 「nothing to show」 does.
  const notice = expanded && (f.patch || f.truncated || !f.note) ? patchNotice(f, lines) : '';
  return (
    <View style={[s.sheet, { backgroundColor: t.card, borderColor: t.line }]}>
      <Pressable disabled={names} onPress={() => onOpen(f.path)} style={[s.fh, expanded && { borderBottomWidth: 1, borderColor: t.sep }]}>
        {!names && <Icon name={expanded ? 'down' : 'right'} size={14} width={2} color={t.text} />}
        <Text numberOfLines={1} style={[s.path, { color: t.text }]}>
          {f.path}
        </Text>
        {f.status !== 'M' && <Text style={[s.monoSmall, { color: t.dim }]}>{f.status === '?' || f.status === 'A' ? tr('新') : f.status}</Text>}
        <Text style={[s.monoSmall, { color: t.ok }]}>+{f.added}</Text>
        <Text style={[s.monoSmall, { color: t.err }]}>−{f.removed}</Text>
        <Pressable
          accessibilityRole="checkbox"
          accessibilityLabel={tr('标为看过')}
          accessibilityState={{ checked: seen }}
          hitSlop={10}
          onPress={() => onTick(f)}
          style={[s.chk, { borderColor: seen ? t.act : t.dim, backgroundColor: seen ? t.act : 'transparent' }]}
        >
          {seen && <Icon name="check" size={13} width={3} color={t.onAct} />}
        </Pressable>
      </Pressable>
      {expanded && !!f.note && <Text style={[s.note, { color: t.dim }]}>{f.note}</Text>}
      {expanded && (!!lines.length || !!notice) && (
        <ScrollView horizontal nestedScrollEnabled directionalLockEnabled showsHorizontalScrollIndicator={false} contentContainerStyle={{ flexGrow: 1 }}>
          <View style={{ flexGrow: 1, paddingBottom: 4 }}>
            {lines.map((l, i) =>
              l.kind === 'hunk' ? (
                <Text key={i} style={[s.dl, { color: t.dim, paddingLeft: 40 }]}>
                  {l.text}
                </Text>
              ) : (
                <View key={i} style={[s.row, l.kind === 'add' && { backgroundColor: t.okBg }, l.kind === 'del' && { backgroundColor: t.errBg }]}>
                  <Text style={[s.dl, s.no, { color: t.dim }]}>{l.no}</Text>
                  <Text style={[s.dl, { color: t.text }]}>
                    {l.kind === 'add' ? '+ ' : l.kind === 'del' ? '- ' : '  '}
                    {l.text}
                  </Text>
                </View>
              ),
            )}
            {!!notice && <Text style={[s.dl, { color: t.dim, paddingLeft: 12 }]}>{notice}</Text>}
          </View>
        </ScrollView>
      )}
    </View>
  );
});

type DiffAction = 'idle' | 'asking' | 'sendingEdit' | 'sending';

/** `turn`, `at` and `session`: opened from a stretch of work that changed files, which began at
 * `at` in that conversation. */
type DiffRoute = { machine: string; terminal?: string; cwd?: string; turn?: string; at?: string; session?: string };

type DiffTarget = {
  device?: string;
  online: boolean;
  offlineError?: string;
  canDiff: boolean;
  canTurn: boolean;
  canSend: boolean;
  session: string | null;
  phase: Phase | null;
};

export default function DiffScreen() {
  const { machine, terminal, cwd, turn, at, session } = useLocalSearchParams<DiffRoute>();
  // Subscribe only to this computer's connection/diff capabilities and the target card's
  // session/phase, so other machines or unrelated card churn never re-renders the diff view.
  const selectTarget = useCallback(
    (state: HubState): DiffTarget => {
      const m = state.machines.find((x) => x.id === machine);
      const card = terminal ? m?.cards.find((c) => c.id === terminal) : undefined;
      return {
        device: m?.link.device,
        online: m?.status === 'online',
        offlineError: m?.status === 'online' ? undefined : m?.error,
        canDiff: supports(m, 'diff'),
        canTurn: !!terminal && supports(m, 'turndiff'),
        canSend: supports(m, 'send'),
        session: card?.session ?? null,
        phase: card?.phase ?? null,
      };
    },
    [machine, terminal],
  );
  const target = useHubSelector(selectTarget, shallowEqual);
  return (
    <DiffDetail
      key={JSON.stringify([machine, target.device, terminal, cwd, target.session])}
      machine={machine}
      terminal={terminal}
      cwd={cwd}
      turn={turn}
      at={at}
      session={session}
      target={target}
    />
  );
}

function DiffDetail({ machine, terminal, cwd, turn, at, session, target }: DiffRoute & { target: DiffTarget }) {
  const t = useTheme();
  const bottom = useBottom();
  const { online, offlineError, canDiff: can, canTurn, canSend, session: cardSession, phase } = target;
  // Read again when the Agent starts or ends a turn: a change asked for from this page lands
  // while it is open (2026-11-17 phone walk: +2 −1 stayed after the edit).
  const [diff, setDiff] = useState<Shown | null>(null);
  const [error, setError] = useState('');
  // Nothing chosen until the first read says which part has something; a tap chooses.
  const [picked, setPicked] = useState<ChangesTab | null>(turn ? 'turn' : null);
  // Later reads keep the part the page opened on: what the Agent does meanwhile must not swap
  // it under the reader.
  const opened = useRef<ChangesTab | null>(null);
  const [openSet, setOpen] = useState<Record<string, boolean>>({});
  // A second tap, or Return and Send, can arrive before React redraws.
  // Each call would otherwise receive its own request id, even for the same text.
  const [action, setAction] = useState<DiffAction>('idle');
  const currentAction = useRef<DiffAction>('idle');
  const transition = (from: DiffAction, to: DiffAction) => {
    if (currentAction.current !== from) return false;
    currentAction.current = to;
    setAction(to);
    return true;
  };
  const [sent, setSent] = useState('');
  const { has: isReviewed, toggle: toggleReviewed } = useReviewed(machine, diff ? (diff.tab === 'turn' ? `${diff.cwd}#turn` : diff.cwd) : '', !!diff?.summary);
  const focused = useIsFocused();
  const visit = useRef<symbol | null>(null);
  useLayoutEffect(() => {
    visit.current = focused ? Symbol() : null;
    return () => { visit.current = null; };
  }, [focused]);

  useEffect(() => {
    const r = online && can ? remote(machine) : null;
    if (!r) return;
    let live = true;
    const ask = (part: ChangesTab) => r.request<Diff>('diff', part === 'turn' ? { terminal, turn: true } : terminal ? { terminal } : { cwd });
    openChanges(ask, canTurn ? (picked ?? opened.current ?? 'auto') : 'tree', canTurn)
      .then(({ tab, diff: d }) => {
        if (!live) return;
        opened.current = tab;
        setDiff({ ...d, tab, session: cardSession });
        setError('');
        // The first file starts open, the rest folded.
        if (d.files[0]) setOpen((o) => (Object.keys(o).length ? o : { [d.files[0].path]: true }));
      })
      .catch((e) => live && setError((e as Error).message));
    return () => {
      live = false;
    };
  }, [online, can, canTurn, picked, machine, terminal, cwd, cardSession, phase]);

  const tab = diff?.tab ?? picked ?? 'tree';
  const pick = (to: ChangesTab) => {
    if (to === tab && diff) return;
    setPicked(to);
    setDiff(null);
    setError('');
    setOpen({});
  };

  const toggleOpen = useCallback((path: string) => setOpen((o) => ({ ...o, [path]: !o[path] })), []);
  const files = diff?.files ?? [];
  const summaryOnly = !!diff?.summary;
  const check = checkLine(diff?.checks);
  const seen = files.filter(isReviewed).length;
  const ofTurn = diff?.tab === 'turn';
  const began = diff?.turn_began ? clock(diff.turn_began) : '';
  const words = ofTurn
    ? turnWords(began, fromEarlier({ at: Number(at), session }, { started: diff.turn_began, session: diff.session }))
    : diffWords(diff);
  const say = async (text: string, from: 'idle' | 'asking') => {
    const started = visit.current;
    const sending = from === 'asking' ? 'sendingEdit' : 'sending';
    if (!started || !terminal || !diff || !transition(from, sending)) return;
    try {
      // A tap from the old editor can arrive before the new pairing remounts this page.
      if (!target.device || getMachine(machine)?.link.device !== target.device) {
        throw new Error(tr('这条消息的配对已更换或无法确认。请先检查原对话，再手动发送。'));
      }
      const kept = await sendToConversation(machine, { id: terminal, session: diff.session }, text);
      if (!kept) setSent(text);
      else if (visit.current === started) oops(kept === 'queued'
        ? tr('前面还有消息待发，这条已存到对话的「未发送」里')
        : tr('没发出去：电脑的输入框里有没发的字。请回到对话的「未发送」里查看这条消息'));
      transition(sending, 'idle');
    } catch (e) {
      transition(sending, from);
      if (visit.current === started) oops((e as Error).message);
    }
  };
  const renderFile = useCallback(
    ({ item: f }: ListRenderItemInfo<DiffFile>) => (
      <FileCard
        f={f}
        t={t}
        seen={isReviewed(f)}
        onTick={toggleReviewed}
        open={!!openSet[f.path]}
        onOpen={toggleOpen}
        names={summaryOnly}
      />
    ),
    [t, isReviewed, toggleReviewed, openSet, toggleOpen, summaryOnly],
  );

  return (
    <View style={{ flex: 1, backgroundColor: t.bg }}>
      <Nav
        big
        title={canTurn ? tr('改动') : words.title}
        sub={
          diff ? (
            <Text style={{ fontSize: 12, color: t.dim }} numberOfLines={1}>
              <Text style={{ color: t.ok }}>+{diff.added}</Text> <Text style={{ color: t.err }}>−{diff.removed}</Text>
              {` · ${tr('{n} 个文件', { n: files.length })}${diff.branch ? ` · ${diff.branch}` : ''}${began ? ` · ${tr('{time} 开始', { time: began })}` : ''}`}
            </Text>
          ) : undefined
        }
      />
      {canTurn && (
        <View style={s.tabs}>
          <PartTabs on={tab} onPick={pick} tabs={[{ key: 'turn', label: tr('这一轮') }, { key: 'tree', label: tr('未提交') }]} />
        </View>
      )}
      {!online ? (
        <Notice text={offlineError ?? tr('电脑没连上')} />
      ) : !can ? (
        <Notice text={tr(NOT_YET)} />
      ) : error ? (
        <Notice text={error} />
      ) : !diff ? (
        <ActivityIndicator style={{ marginTop: 40 }} />
      ) : (
        <>
          <FlatList
            data={files}
            keyExtractor={diffFileKey}
            renderItem={renderFile}
            directionalLockEnabled
            initialNumToRender={10}
            maxToRenderPerBatch={8}
            windowSize={5}
            contentContainerStyle={{ paddingHorizontal: 12, paddingTop: 4, paddingBottom: 16, gap: 10 }}
            ListHeaderComponent={words.note !== '' ? <Text style={{ fontSize: 12, color: t.dim, paddingHorizontal: 4 }}>{words.note}</Text> : undefined}
            ListEmptyComponent={<Notice text={words.empty} />}
            ListFooterComponent={diff.truncated ? <Notice text={tr('改动未完整显示，请到电脑上查看')} /> : undefined}
          />
          {files.length > 0 && (
            <View style={[s.sheet, s.sum, { backgroundColor: t.card, borderColor: t.line, marginBottom: bottom + 8 }]}>
              <View style={{ flexDirection: 'row', alignItems: 'center', gap: 10 }}>
                <View style={[s.okIcon, { backgroundColor: seen === files.length ? t.okBg : t.well }]}>
                  <Icon name="check" size={18} width={2.2} color={seen === files.length ? t.ok : t.dim} />
                </View>
                <View style={{ gap: 1, flex: 1 }}>
                  <Text style={{ fontSize: 16, fontWeight: TITLE_WEIGHT, color: t.text }}>
                    {tr('看过 {seen} / {n} 个文件', { seen, n: files.length })}
                  </Text>
                  <Text numberOfLines={2} style={{ fontSize: 12, color: !sent && check?.failed && !check.stale ? t.err : t.dim }}>
                    {sent ? tr('已发给它：{text}', { text: sent }) : (check?.text ?? tilde(diff.cwd))}
                  </Text>
                </View>
              </View>
              {terminal && canSend && (
                <View style={{ flexDirection: 'row', gap: 8 }}>
                  <Btn tall label={tr('要求修改')} disabled={action !== 'idle'} onPress={() => transition('idle', 'asking')} />
                  {!ofTurn && <Btn tall primary label={tr('让它提交')} disabled={action !== 'idle'} onPress={() => say(notUi('提交吧'), 'idle')} />}
                </View>
              )}
            </View>
          )}
        </>
      )}
      <SayDialog
        visible={action === 'asking' || action === 'sendingEdit'}
        busy={action === 'sendingEdit'}
        title={tr('要求修改')}
        placeholder={tr('比如：偏移量别写死，取标题栏的高度')}
        action={tr('发给它')}
        onClose={() => transition('asking', 'idle')}
        onSend={(text) => say(text, 'asking')}
      />
    </View>
  );
}

const s = StyleSheet.create({
  tabs: { flexDirection: 'row', paddingHorizontal: 12, paddingBottom: 10 },
  note: { fontSize: 12, lineHeight: 18, paddingHorizontal: 12, paddingTop: 8 },
  sheet: { borderWidth: 1, borderRadius: 20, overflow: 'hidden' },
  fh: { flexDirection: 'row', alignItems: 'center', gap: 8, paddingVertical: 10, paddingHorizontal: 12 },
  path: { fontFamily: mono, fontSize: 12, flexShrink: 1 },
  monoSmall: { fontFamily: mono, fontSize: 12 },
  chk: { width: 20, height: 20, borderRadius: 6, borderWidth: 1.5, marginLeft: 'auto', alignItems: 'center', justifyContent: 'center' },
  row: { flexDirection: 'row', gap: 10, paddingHorizontal: 12 },
  dl: { fontFamily: mono, fontSize: 12, lineHeight: 21 },
  no: { width: 28, textAlign: 'right' },
  sum: { marginHorizontal: 12, padding: 14, gap: 12 },
  okIcon: { width: 36, height: 36, borderRadius: 10, alignItems: 'center', justifyContent: 'center' },
});
