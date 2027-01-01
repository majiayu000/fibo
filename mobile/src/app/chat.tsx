// One conversation: your words in grey bubbles, the Agent's flat, its work folded into a
// line that opens each call it made; the approval or question it waits on; a composer card whose
// send key turns into stop while the Agent runs.
import { router, useIsFocused, useLocalSearchParams } from 'expo-router';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, FlatList, Keyboard, Pressable, Text, View } from 'react-native';
import { approve, canAnswer, deny, oops, pressWaitKey } from '@/actions';
import { type ControlTarget, approvalScope, stopTurn, writeAgentControl } from '@/remote/agentControl';
import { Hole } from '@/remote/gap';
import { ChatPoll, type HistoryPage, mergeChat as merge, pageLines, readChatPage } from '@/remote/chatHistory';
import { type Card, type Machine, getMachine, refresh, remote, speaksV2, supports, transcribe, useHub } from '@/remote/hub';
import { UNSURE } from '@/remote/named';
import { CHECK_PREVIOUS, sendOrKeep } from '@/remote/sendMessage';
import { useAsk } from '@/remote/useAsk';
import { useSuggestion } from '@/remote/useSuggestion';
import { cacheChat, cachedChat } from '@/store/chatCache';
import { chatDraft, chatDraftKey, hasWords } from '@/store/chatDraft';
import { type Unsent, useOutbox } from '@/store/outbox';
import { type Pending, addPending, beginQueuedNow, pendingDisplayMatches, queuedForNow, queuedNowReceipt, retainOpenChatPending, retireLogged, schedulePendingExpiry, updatePending, usePending, useQueuedNowInFlight } from '@/store/pending';
import { pairSent, rememberSent, useSentPictures } from '@/store/sentPictures';
import { countUse } from '@/store/suggestionCounts';
import { suggestionStats } from '@/store/suggestions';
import { rowAnswers } from '@/ui/answers';
import { CmdPreview } from '@/ui/cmdpreview';
import { type How, queuedControlTarget, sendsNow, steerable } from '@/ui/busy';
import { ChatNav, ElsewhereLine } from '@/ui/chatnav';
import { type Held, type Route, type Target, chatTarget } from '@/ui/chatTarget';
import { ChatFactsView } from '@/ui/chatfacts';
import { ChatCompletion } from '@/ui/completion';
import { Composer } from '@/ui/composer';
import { EndedPanel, LaunchPanel } from '@/ui/endedpanel';
import { type Shown, otherCard, otherId, runsElsewhere } from '@/ui/others';
import { chatFacts } from '@/ui/facts';
import { AfterLimit } from '@/ui/afterlimit';
import { KeyboardSafe } from '@/ui/keyboard';
import { LiveWork, type LiveProps } from '@/ui/livework';
import { FirstAsk } from '@/ui/firstAsk';
import { StopLine } from '@/ui/stopLine';
import { cutShort } from '@/ui/toolview';
import { QueuedSheet } from '@/ui/queuedsheet';
import type { Picture } from '@/ui/pictures';
import { asksElsewhere, asksElsewhereLine } from '@/ui/inbox';
import { Btn, Notice, mono } from '@/ui/kit';
import { type Message, Theirs } from '@/ui/message';
import { offlineWords } from '@/ui/offline';
import { useOpening } from '@/ui/opening';
import { PendingLine, pendingText } from '@/ui/pendingLine';
import { partialWords, readBackWords } from '@/ui/parse';
import { WaitPanel } from '@/ui/waitpanel';
import { cardWait, sendBlocked, starting as startingView } from '@/ui/waits';
import { TerminalSheet } from '@/ui/sheets';
import { hasEffort, type ModeKind } from '@/ui/modes';
import { ModeSheet } from '@/ui/modesheet';
import { agentName } from '@/ui/status';
import { UnsentLine } from '@/ui/unsentLine';
import { useStopUnsure } from '@/ui/useStopUnsure';
import { useWordsFollow } from '@/ui/useWordsFollow';
import { messageTargets } from '@/ui/sent';
import { UserLine } from '@/ui/userLine';
import { useTheme } from '@/ui/theme';
import { useFiles } from '@/ui/useFiles';
import { useSettled } from '@/ui/useHold';
import { useLivePermission } from '@/ui/useLivePermission';
import { lang, tr } from '@/i18n';

type ControlSelection = { machine: string; terminal: string; target: ControlTarget };
type Line = { kind: 'msg'; m: Message } | { kind: 'pending'; p: Pending; awaitingLog: boolean } | { kind: 'unsent'; item: Unsent } | { kind: 'live'; p: LiveProps };

export default function Chat() {
  const { machine, terminal, session } = useLocalSearchParams<{ machine: string; terminal?: string; session?: string }>();
  return <Visit key={JSON.stringify([machine, terminal, session])} machine={machine} route={{ terminal, session }} />;
}

/** One visit keeps the conversation it opened on: `chatTarget` says what became of it. */
function Visit({ machine, route }: { machine: string; route: Route }) {
  const { machines } = useHub();
  const m = machines.find((x) => x.id === machine);
  const device = m?.link.device;
  const [held, setHeld] = useState<Held | null>(null);
  const [readSession, setReadSession] = useState<string | null>(null);
  const [saved] = useState(() => (route.terminal ? cachedChat<Message>(machine, route.terminal, device)?.session ?? null : null));
  const t = useTheme();
  const writing = held ? hasWords(chatDraft({ machine, device, terminal: held.terminal, session: held.session })) : false;
  const target = chatTarget(m, route, held, saved, writing, readSession);
  if (target.held !== held) setHeld(target.held);
  // Do not bind a cached session or mount a composer from the pre-open snapshot.
  if (target.state === 'opening') {
    return (
      <View style={{ flex: 1, backgroundColor: t.bg }}>
        <ChatNav m={m} live={false} named={machines.length > 1} />
        {m?.error ? <Notice text={m.error} /> : <ActivityIndicator style={{ marginTop: 40 }} />}
      </View>
    );
  }
  const { terminal, card, session } = target;
  return <ChatDetail key={JSON.stringify({ machine, terminal, device, session })} {...{ machine, terminal, device, machines, m, card, target, cardSession: session }} onRead={setReadSession} />;
}

type ChatDetailProps = {
  machine: string;
  terminal: string;
  device: string | undefined;
  machines: Machine[];
  m: Machine | undefined;
  card: Card | undefined;
  target: Target;
  cardSession: string | null | undefined;
  onRead: (session: string) => void;
};

function ChatDetail({ machine, terminal, device, machines, m, card, target, cardSession, onRead }: ChatDetailProps) {
  const t = useTheme();
  const online = m?.status === 'online';
  const { pane } = target;
  // Shown in no terminal, it is kept on this phone by its own id.
  const shelf = terminal || otherId(cardSession ?? '');
  const tools = speaksV2(m);
  const queued = useOutbox();
  // Android can swallow the next tap if the pressed row unmounts before the finger lifts.
  // Keep just this chat's rows on screen. The outbox itself drops the message immediately.
  const [heldOutbox, setHeldOutbox] = useState<Unsent[] | null>(null);
  const unsentItems = heldOutbox ?? queued;
  const [cached] = useState(() => {
    if (cardSession === null) return null;
    const saved = cachedChat<Message>(machine, shelf, device);
    return cardSession === undefined || saved?.session === cardSession ? saved : null;
  });
  // A timer may fire before React commits the remount after a pairing change.
  const readRemote = useCallback(
    () => device && getMachine(machine)?.link.device === device ? remote(machine) : null,
    [machine, device],
  );
  const saveChat = useCallback((session: string, messages: Message[]) => {
    cacheChat(machine, shelf, session, messages, device);
  }, [machine, shelf, device]);
  const [messages, setMessages] = useState<Message[]>(() => cached?.messages ?? []);
  const [session, setSession] = useState<string | null>(() => cached?.session ?? null);
  const [fromCache, setFromCache] = useState(!!cached);
  const showingCache = useRef(!!cached);
  const sentPictures = useSentPictures();
  const [more, setMore] = useState(false);
  const [partial, setPartial] = useState(false);
  const [readingBack, setReadingBack] = useState(false);
  const [readFailed, setReadFailed] = useState('');
  // Read as far as it can be and the computer still says part is missing: nothing more to try.
  const [readAll, setReadAll] = useState(false);
  const paging = useRef(false);
  const [loading, setLoading] = useState(true);
  // Reading history on reconnect cannot settle an unconfirmed send.
  const [historyError, setHistoryError] = useState('');
  const [error, setError] = useState('');
  const clearError = useCallback(() => setError(''), []);
  const { draftSession, sendSession } = messageTargets(session, online, target);
  const draftTarget = useMemo(() => ({ machine, device, terminal, session: draftSession }), [machine, device, terminal, draftSession]);
  const outbox = useMemo(
    () => unsentItems.filter((u) => u.machine === machine && u.terminal === terminal && u.session === draftSession),
    [unsentItems, machine, terminal, draftSession],
  );
  const focused = useIsFocused();
  useWordsFollow(draftTarget, target.state === 'live' && !!card?.session && card.session === draftSession, focused);
  const pending = usePending(draftTarget);
  useLayoutEffect(() => {
    if (focused) return retainOpenChatPending(draftTarget);
  }, [draftTarget, focused]);
  const setPending = useCallback(
    (change: (p: Pending[]) => Pending[]) => updatePending(draftTarget, change),
    [draftTarget],
  );
  const displayedSession = session && card?.session === session && !fromCache ? session : null;
  const displayedTurn = card?.turn ?? '';
  const activeKey = chatDraftKey(draftTarget);
  const noticeScope = useMemo(() => ({ key: activeKey }), [activeKey]);
  const activeNotice = useRef<{ scope: typeof noticeScope; turnStamp: string } | null>(null);
  useLayoutEffect(() => {
    activeNotice.current = { scope: noticeScope, turnStamp: displayedSession ? displayedTurn : '' };
    return () => { activeNotice.current = null; };
  }, [noticeScope, displayedSession, displayedTurn]);
  // A reply still settles the request for its original target. Only its notice follows this screen.
  function showActionNotice(message: string, turn?: string) {
    const current = activeNotice.current;
    if (current?.scope === noticeScope && (turn === undefined || current.turnStamp === turn)) setError(message);
  }

  const scopedControls = supports(m, 'agentcontrol');
  const running = online && card?.phase === 'working';
  const awaitingReply = !!(online && (card?.approval || card?.phase === 'waiting'));
  const turnActive = !!(running || awaitingReply);
  const canChangeMode = !!displayedSession && scopedControls && supports(m, 'setmode');
  const livePerm = useLivePermission({
    machine,
    terminal,
    card,
    online: !!online,
    session: displayedSession,
    forTurn: displayedTurn,
    canSetMode: canChangeMode,
  });
  const sendingQueue = useQueuedNowInFlight(draftTarget, displayedTurn);
  const canSendNow = !!running && !!displayedSession && !!displayedTurn && scopedControls
    && supports(m, 'sendnow') && sendsNow(card?.controls) && !sendingQueue && pending.some((p) => queuedForNow(p, displayedTurn));
  // What asks you in another conversation: said here, or it waits until you go back home.
  const elsewhere = useMemo(() => asksElsewhereLine(asksElsewhere(machines, machine, terminal, cardSession)), [machines, machine, terminal, cardSession]);
  // Keep the closing animation, but never reuse a prior snapshot on the next open.
  const term = useOpening();
  const [queuedOpen, setQueuedOpen] = useState<ControlTarget | null>(null);
  const displayedQueue = queuedControlTarget(queuedOpen, displayedSession, displayedTurn, focused && canSendNow);
  const activeQueue = useRef<ControlTarget | null>(null);
  useLayoutEffect(() => {
    activeQueue.current = displayedQueue;
    if (queuedOpen && !displayedQueue) setQueuedOpen(null);
    return () => { activeQueue.current = null; };
  }, [displayedQueue, queuedOpen]);
  function closeQueue() {
    if (!displayedQueue || activeQueue.current !== displayedQueue) return false;
    activeQueue.current = null;
    setQueuedOpen(null);
    return true;
  }
  // The box keeps its focus under the sheet, and Android hands it back when the sheet closes:
  // after 「立刻发送」 the keyboard came up on its own (real phone, 2026-11-11). Let go of it first.
  const openQueued = useCallback(() => {
    if (!canSendNow || !displayedSession || !displayedTurn) return;
    Keyboard.dismiss();
    setQueuedOpen({ session: displayedSession, turn: displayedTurn });
  }, [canSendNow, displayedSession, displayedTurn]);
  const [picking, setPicking] = useState<(ControlSelection & { kind: ModeKind }) | null>(null);
  const { turn: selectedTurn } = picking?.target ?? {};
  const displayedMode = focused && picking?.machine === machine && picking.terminal === terminal
    && picking.target.session === displayedSession && selectedTurn === displayedTurn ? picking : null;
  const activeMode = useRef<typeof picking>(null);
  useLayoutEffect(() => {
    activeMode.current = displayedMode;
    if (picking && !displayedMode) setPicking(null);
    return () => { activeMode.current = null; };
  }, [displayedMode, picking]);
  function closeMode() {
    if (!displayedMode || activeMode.current !== displayedMode) return;
    // A reply can arrive before the dismissal renders.
    activeMode.current = null;
    setPicking(null);
  }
  function showModeError(message: string) {
    if (displayedMode && activeMode.current === displayedMode) oops(message);
  }
  function openMode(kind: ModeKind) {
    if (!displayedSession) return;
    if (!scopedControls) {
      setError(tr('手机和电脑的 Fibo 协议不一致，请把两端更新到同一版本'));
      return;
    }
    setPicking({ machine, terminal, kind, target: { session: displayedSession, turn: displayedTurn } });
  }
  const generation = useRef<string | null>(null);
  const last = useRef(0);
  // Sent from further up, the words and their reply would land off screen, as if nothing went.
  const list = useRef<FlatList>(null);
  const toLatest = () => list.current?.scrollToOffset({ offset: 0, animated: false });
  last.current = messages.at(-1)?.seq ?? 0;

  // The newest page; again whenever the connection comes back, and when the terminal's
  // card names another conversation (a new one started in the same terminal).
  const shown = useRef<string | null>(null);
  const mounted = useRef(false);
  const hole = useRef(new Hole());
  useLayoutEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  useEffect(() => {
    const r = online ? readRemote() : null;
    // A shell without a session has nothing to fetch; do not inspect translated errors.
    if (!r || !cardSession) {
      setLoading(false);
      return;
    }
    let live = true;
    setLoading(true);
    const extra = tools ? { tools: true } : {};
    const requestedGeneration = generation.current;
    // Catch-up belongs to the page this request installs.
    let scope = { session: shown.current, generation: requestedGeneration };
    const stillCurrent = () => live && shown.current === scope.session && generation.current === scope.generation;
    readChatPage<Message>(
      fields => r.request<HistoryPage<Message>>('chat', fields), { ...(terminal ? { terminal } : {}), session: cardSession, limit: 50, ...extra }, requestedGeneration,
    )
      .then(async (page) => {
        if (!live || page.session !== cardSession || (shown.current === page.session && generation.current !== requestedGeneration)) return;
        // What was kept from last time is replaced, never merged: the log may have moved on.
        const same = !showingCache.current && (shown.current === null || shown.current === page.session);
        showingCache.current = false;
        setFromCache(false);
        const had = same && !page.reset ? last.current : 0;
        generation.current = page.generation;
        shown.current = page.session;
        scope = { session: page.session, generation: page.generation };
        if (!same || page.reset) {
          setReadAll(false);
          setReadFailed('');
          // Save the authoritative replacement before the screen can close or go offline again.
          saveChat(page.session, page.messages);
        }
        setSession(page.session);
        onRead(page.session);
        setMore(page.more);
        setPartial(!!page.partial);
        // Another conversation: its messages replace the old one's, not join them.
        setMessages((have) => (same ? merge(have, page.messages, page.reset) : page.messages));
        setHistoryError('');
        setLoading(false); // Newer messages can arrive while the older gap is filling.
        // Back after a while: what came between the last one seen and this page.
        const gap = await hole.current.fill<Message>(`${page.session} ${page.generation}`,
          async (after, limit) => {
            if (!stillCurrent()) return [];
            const p = await r.request<HistoryPage<Message>>('chat', { session: page.session, after, limit, ...extra });
            return p.generation === page.generation ? pageLines(p) : [];
          },
          had, page.messages[0]?.seq, page.more, stillCurrent,
        );
        if (gap.length) setMessages((have) => merge(have, gap));
      })
      .catch((e) => stillCurrent() && setHistoryError(e.message))
      .finally(() => live && setLoading(false));
    return () => {
      live = false;
    };
  }, [online, readRemote, terminal, cardSession, tools, saveChat, onRead]);

  // Kept for next time the computer is away; a second after the last change, not on every one.
  useEffect(() => {
    if (!online || !session || fromCache || !messages.length) return;
    const keep = setTimeout(() => saveChat(session, messages), 1000);
    return () => clearTimeout(keep);
  }, [online, session, fromCache, messages, saveChat]);

  // The Agent's words mid-turn raise no event. Poll while visible and catch up on return.
  const [poll] = useState(() => new ChatPoll());
  useEffect(() => poll.watch(focused, online && !loading ? session : null, async (id, current) => {
    const r = readRemote();
    if (!r || shown.current !== id) return;
    const requestedGeneration = generation.current;
    const stillCurrent = () => current() && shown.current === id && generation.current === requestedGeneration && readRemote() === r;
    const page = await readChatPage<Message>(fields => {
      // A history rewrite can request a second page. Don't follow it into a different visit.
      if (!stillCurrent() || fields.session !== id) throw new Error('stale chat history');
      return r.request<HistoryPage<Message>>('chat', fields);
    }, { session: id, after: last.current, ...(tools ? { tools: true } : {}) }, requestedGeneration);
    if (!stillCurrent() || page.session !== id) return;
    generation.current = page.generation;
    if (page.reset) {
      setMore(page.more);
      setPartial(!!page.partial);
      setReadAll(false);
      setReadFailed('');
      saveChat(page.session, page.messages);
    }
    if (page.messages.length || page.reset) setMessages((have) => merge(have, page.messages, page.reset));
  }), [poll, session, online, loading, readRemote, tools, focused, saveChat]);

  // A sent message shows until the log has it. Sent while the Agent works, it waits in the
  // Agent's own queue until the step at hand is done, which can take minutes: it stays as long
  // as the turn runs, and half a minute after.
  const ranAt = useRef({ terminal: '', at: 0 });
  if (ranAt.current.terminal !== activeKey) ranAt.current = { terminal: activeKey, at: 0 };
  if (turnActive) ranAt.current.at = Date.now() / 1000;
  const history = generation.current;
  useEffect(() => {
    setPending((p) => retireLogged(p, messages, history, (x, m) => x.copies && pairSent(x.copies, m.at, m.text)));
  }, [messages, history, setPending]);
  useEffect(() => schedulePendingExpiry(pending, turnActive, ranAt.current.at, setPending),
    [pending, turnActive, setPending]);

  const canReadBack = partial && !more && !readAll && supports(m, 'backfill');
  // Scrolled to the top: the next page, or when the index ends, the next stretch of the log.
  const older = useCallback(async () => {
    const r = readRemote();
    if (!r || !session || paging.current) return;
    if (!canReadBack && !(more && messages.length)) return;
    const requestedGeneration = generation.current;
    const stillCurrent = () => mounted.current && shown.current === session && generation.current === requestedGeneration;
    if (!stillCurrent()) return;
    const stalePage = Symbol('stale chat history');
    paging.current = true;
    const extra = tools ? { tools: true } : {};
    try {
      if (canReadBack) {
        setReadingBack(true);
        setReadFailed('');
        // Each call reads for at most about a second; a stretch of the log may hold no message.
        let reply = await r.request<{ added?: number; done?: boolean }>('backfill', { session });
        while (!reply.added && !reply.done && stillCurrent()) {
          reply = await r.request<{ added?: number; done?: boolean }>('backfill', { session });
        }
        if (!stillCurrent()) return;
        if (reply.done) setReadAll(true);
      }
      const before = messages[0] ? { before: messages[0].seq } : { limit: 50 };
      const page = await readChatPage<Message>(fields => {
        // A history reset can make readChatPage fetch again after the first response.
        if (!stillCurrent()) throw stalePage;
        return r.request<HistoryPage<Message>>('chat', fields);
      }, { session, ...before, ...extra }, requestedGeneration);
      if (!stillCurrent()) return;
      generation.current = page.generation;
      if (page.reset) {
        setReadAll(false);
        setReadFailed('');
        saveChat(page.session, page.messages);
      }
      setMore(page.more);
      setPartial(!!page.partial);
      setMessages((have) => merge(have, page.messages, page.reset));
    } catch (e) {
      if (e !== stalePage && stillCurrent()) setReadFailed((e as Error).message);
    } finally {
      paging.current = false;
      if (mounted.current) setReadingBack(false);
    }
  }, [readRemote, session, more, messages, tools, canReadBack, saveChat]);

  const approval = !!(online && card?.approval);
  const waiting = online && card?.phase === 'waiting' && !card.approval ? card.waiting : null;
  const waitKind = waiting ? card?.wait_kind ?? null : null;
  const preview = online && card ? startingView(card) : null;
  const starting = !!preview;
  const view = cardWait(card, waiting, waitKind) ?? preview;
  // Repeating the text confirms the menu that showed the warning.
  const instance = card?.wait_instance;
  // A disconnect hides the controls, but the last question is still the draft's target.
  const answering = view?.question || view?.own || (!online && (card?.wait_kind === 'question' || card?.own_answer));
  const waitScope = useMemo(
    () => ({ chat: noticeScope, cardSession, turn: displayedTurn, instance, approval, waiting, waitKind, starting }),
    [noticeScope, cardSession, displayedTurn, instance, approval, waiting, waitKind, starting],
  );
  const guarded = useRef<{ scope: typeof waitScope; text: string | null; notice: string } | null>(null);
  useEffect(() => {
    const before = guarded.current;
    if (!before || before.scope === waitScope) return;
    guarded.current = null;
    setError((message) => (message === before.notice ? '' : message));
  }, [waitScope]);

  /**
   * Sends `text`; while the computer is away it waits in the outbox instead. Pictures go to the
   * computer first, which then pastes each before the words; they need it online.
   */
  async function send(text: string, pictures: Picture[] = [], how?: How): Promise<boolean> {
    const previous = guarded.current;
    const again = previous?.scope === waitScope && previous.text === text;
    const blocked = approval
      ? tr('它在等你批准，先允许或拒绝，再发送消息')
      : sendBlocked(view, waiting, again, waitKind);
    if (blocked) {
      guarded.current = { scope: waitScope, text, notice: blocked };
      showActionNotice(blocked);
      return false;
    }
    if (previous?.scope === waitScope) previous.text = null;
    if (answering && card) {
      if (!online) return false;
      if (pictures.length) throw new Error(tr('答题只支持文字，请先移除图片或返回主输入框'));
      await pressWaitKey(machine, device, card, { answer: text });
      showActionNotice('');
      return true;
    }
    const to = sendSession;
    // Picked back up and not yet running there: the words stay in the box.
    if (!to || !device || (online && card && card.session !== to)) {
      showActionNotice(tr('尚未识别对话，暂时不能发送'));
      return false;
    }
    if (!online && pictures.length) {
      showActionNotice(tr('电脑没连上，图片要连上后才能发'));
      return false;
    }
    // A later success must not clear another message's failure notice.
    showActionNotice('');
    if (!online) {
      // Queued only once it is saved; otherwise the words stay in the box.
      try {
        await sendOrKeep(m, { machine, terminal, session: to, text, device });
        toLatest();
        return true;
      } catch (e) {
        showActionNotice((e as Error).message);
        return false;
      }
    }
    const sending = addPending(draftTarget, {
      text, at: Date.now() / 1000, queued: running, pictures: pictures.length, uris: pictures.map((p) => p.uri), how,
      after: last.current, generation: generation.current, sentTurn: displayedTurn,
    });
    toLatest();
    try {
      const kept = await sendOrKeep(m, { machine, device, terminal, session: to, text, pictures }, how, (images) => {
        // Keep the copies before the send so the log line can find them.
        const copies = rememberSent(machine, terminal, to, images, pictures);
        if (copies) setPending((p) => p.map((x) => (x.id === sending ? { ...x, copies } : x)));
      });
      setPending((p) => (kept ? p.filter((x) => x.id !== sending) : p.some((x) => x.id === sending) ? p.map((x) => (x.id === sending ? { ...x, delivered: true } : x)) : p));
      return true;
    } catch (e) {
      setPending((p) => p.filter((x) => x.id !== sending));
      const why = (e as Error).message;
      showActionNotice(why === tr(UNSURE) || why === tr(CHECK_PREVIOUS) ? why : tr('没发出去：{why}', { why }));
      return false;
    }
  }

  // Queued messages go to the Agent now, not after the step at hand: its queue goes as one.
  async function sendNow() {
    if (!displayedQueue || !closeQueue()) return;
    const { turn: requestedTurn } = displayedQueue;
    const finish = beginQueuedNow(draftTarget, requestedTurn);
    if (!finish) return;
    const settle = queuedNowReceipt(pending, requestedTurn);
    try {
      await writeAgentControl(machine, 'sendnow', { terminal, ...displayedQueue });
      setPending(settle);
      showActionNotice('', requestedTurn);
    } catch (e) {
      showActionNotice(tr('没立刻发出去：{why}', { why: (e as Error).message }), requestedTurn);
    } finally {
      finish();
    }
  }

  async function press(key: string) {
    if (!card) return;
    try {
      await pressWaitKey(machine, device, card, key);
      showActionNotice('');
    } catch (e) {
      showActionNotice((e as Error).message);
    }
  }

  useStopUnsure(online && !turnActive, error, clearError);
  async function stop() {
    if (!card || !displayedSession || !displayedTurn) return;
    try {
      const done = await stopTurn(machine, device, card);
      showActionNotice(done?.closed_background ? tr('这一轮中断了。它后台没结束的命令也一起关了。') : '', displayedTurn);
      setTimeout(() => refresh(machine), 300);
    } catch (e) {
      showActionNotice((e as Error).message, displayedTurn);
    }
  }

  const ask = useAsk(machine, card, online, m?.link.device);
  const [askLines, setAskLines] = useState<number | null>(null);
  const answerButtons = rowAnswers(ask, askLines, !!card && canAnswer(m, card, ask));
  const settled = useSettled(JSON.stringify([ask.device, ...approvalScope(card), ask.subject, ask.note, ask.detail, answerButtons]));
  // What names it once its card is gone.
  const face: Shown | undefined = card ?? (target.other ? otherCard(target.other) : target.held?.card);
  const agent = agentName(face);
  // Only Claude offers one, only between turns with nothing else being asked. The card names
  // the turn, so this does not wait on the messages of a conversation still being read.
  const turnEnded = online && card?.controls?.suggestion && card.phase === 'idle' && !card.trust && supports(m, 'suggestion');
  const suggestion = useSuggestion(machine, terminal, card?.session ?? null, turnEnded ? (displayedTurn || null) : null);
  const files = useFiles(m, terminal, session);
  const toTools = useCallback(
    (seq?: number, stopped?: boolean) =>
      router.push({ pathname: '/tools', params: { machine, terminal, session: shown.current ?? '', ...(seq ? { seq: String(seq) } : {}), ...(stopped ? { stopped: '1' } : {}) } }),
    [machine, terminal],
  );
  // What it does since its last message, in the flow where that work's folded line will stand,
  // above the words sent meanwhile: they wait for it, as in the CLI.
  const lastAgentAt = useMemo(() => {
    for (let i = messages.length - 1; i >= 0; i--) if (messages[i].role === 'agent') return messages[i].at;
    return 0;
  }, [messages]);
  // Nothing here opens what the computer cannot list for this Agent; an older one does not say.
  const readsTools = card?.controls?.tools !== false;
  const canList = readsTools && supports(m, 'toolcalls');
  const canLast = readsTools && supports(m, 'toolslast');
  const workflowLines = card?.workflows?.join('\n') ?? '';
  // Stopped before it answered: what it did has no answer to fold above, so it stays here.
  const stopped = !!online && canLast && cutShort(messages, !!running, card?.phase === 'waiting' || !!card?.approval || runsElsewhere(target.other));
  const live: LiveProps | null = useMemo(
    () =>
      session && (workflowLines || (running && (card?.doing || canList)) || stopped)
        ? {
            machine,
            session,
            running: !!running,
            stopped,
            // A word sent mid-turn does not restart the stretch the command count covers.
            since: Math.max(card?.running_since ?? 0, lastAgentAt),
            after: lastAgentAt,
            doing: card?.doing,
            workflows: workflowLines ? workflowLines.split('\n') : undefined,
            steps: (!!running || stopped) && canLast,
            focused,
            onOpen: canList ? () => toTools(undefined, stopped && !running) : undefined,
          }
        : null,
    [session, workflowLines, running, stopped, card?.doing, card?.running_since, lastAgentAt, machine, focused, toTools, canList, canLast],
  );

  // Inverted list: index 0 sits at the bottom. Keep history rows independent of `live`, so
  // `card?.doing` churn does not rebuild the reversed messages array.
  const messageRows = useMemo<Line[]>(
    () => [...messages].reverse().map((m) => ({ kind: 'msg' as const, m })),
    [messages],
  );
  const outboxRows = useMemo<Line[]>(
    () => [...outbox].reverse().map((item) => ({ kind: 'unsent' as const, item })),
    [outbox],
  );
  const pendingRows = useMemo<Line[]>(() => {
    const matched = pendingDisplayMatches(pending, messages, history);
    return [...pending].reverse().map((p) => ({ kind: 'pending' as const, p, awaitingLog: matched.has(p.id) }));
  }, [pending, messages, history]);
  const rows = useMemo<Line[]>(
    () => [...outboxRows, ...pendingRows, ...(live ? [{ kind: 'live' as const, p: live }] : []), ...messageRows],
    [outboxRows, pendingRows, live, messageRows],
  );

  // The hub's heartbeat redraws this screen; a row redraws only when its own message changes.
  const renderItem = useCallback(
    ({ item: l }: { item: Line }) => {
      if (l.kind === 'pending') {
        return (
          <PendingLine
            p={l.p}
            awaitingLog={l.awaitingLog}
            running={!!running}
            waiting={awaitingReply}
            currentTurn={displayedTurn}
            canSendNow={canSendNow}
            controls={card?.controls}
            onOpenQueued={openQueued}
          />
        );
      }
      return l.kind === 'live' ? (
        <LiveWork {...l.p} />
      ) : l.kind === 'msg' ? (
        l.m.role === 'user' ? (
          <UserLine m={l.m} sentPictures={sentPictures} machine={machine} terminal={terminal} session={session} />
        ) : l.m.role === 'stop' ? <StopLine m={l.m} onTools={readsTools ? toTools : undefined} /> : (
          <Theirs m={l.m} agent={agent} onTools={readsTools ? toTools : undefined} files={pane ? files : undefined} />
        )
      ) : (
        <UnsentLine item={l.item} device={device} online={online} onHoldChange={(held) => setHeldOutbox(held ? outbox : null)} />
      );
    },
    [agent, card?.controls, readsTools, toTools, files, pane, canSendNow, openQueued, sentPictures, machine, terminal, session, device, online, running, awaitingReply, displayedTurn, outbox],
  );

  const facts = chatFacts(card, !!online);
  const offlineNotice = online ? '' : target.state !== 'live' ? (m?.status === 'connecting' ? tr('正在连接…') : m?.error ?? tr('电脑没连上')) : offlineWords(m, !!answering, fromCache);

  return (
    <KeyboardSafe style={{ backgroundColor: t.bg }}>
      <ChatNav
        m={m} c={face} live={!!online && (!!card || !!target.other)} named={machines.length > 1}
        right={m && card && displayedSession && !pending.length && !outbox.length && <ChatCompletion key={displayedTurn} m={m} c={card} />}
      />
      <ElsewhereLine line={elsewhere} />
      {!!offlineNotice && <Notice text={offlineNotice} />}
      {online && !!historyError && <Notice tone="danger" text={historyError} />}
      {loading && online && !messages.length ? (
        <ActivityIndicator style={{ marginTop: 40 }} />
      ) : (
        <FlatList
          ref={list}
          inverted
          // Let the history take the remaining space, even after a long reply.
          style={{ flex: 1, minHeight: 0 }}
          data={rows}
          keyExtractor={(l) => (l.kind === 'live' ? 'live' : l.kind === 'msg' ? `m${l.m.seq}` : l.kind === 'pending' ? `p${l.p.id}` : `u${l.item.id}`)}
          renderItem={renderItem}
          initialNumToRender={8}
          maxToRenderPerBatch={6}
          windowSize={9}
          // A failed read-back waits for a tap: a short list stays "at the top", and the note
          // changing height between reading and failing would fire this again, for ever.
          onEndReached={canReadBack && readFailed ? undefined : older}
          onEndReachedThreshold={0.3}
          contentContainerStyle={{ paddingHorizontal: 18, paddingVertical: 14, gap: 10 }}
          // Inverted: its header is what stands under the last message.
          ListHeaderComponent={facts ? <ChatFactsView facts={facts} /> : undefined}
          ListFooterComponent={
            canReadBack && messages.length > 0 ? (
              <Pressable accessibilityRole="button" disabled={readingBack} onPress={older} style={{ paddingVertical: 8 }}>
                <Text style={{ color: t.dim, fontSize: 13, lineHeight: 19, textAlign: 'center' }}>{readBackWords(readingBack, readFailed)}</Text>
              </Pressable>
            ) : partial && !more && messages.length > 0 ? (
              <Text style={{ color: t.dim, fontSize: 13, lineHeight: 19, textAlign: 'center', paddingVertical: 8 }}>{partialWords(messages.length)}</Text>
            ) : undefined
          }
          ListEmptyComponent={
            <Text onPress={canReadBack && !readingBack ? older : undefined} accessibilityRole={canReadBack && !readingBack ? 'button' : undefined} style={{ color: t.dim, textAlign: 'center' }}>
              {canReadBack ? readBackWords(readingBack, readFailed) : partial ? partialWords(0) : !online ? tr('电脑没连上，连上后这里显示这段对话') : cardSession ? tr('这段对话还没有消息') : card?.trust || card?.update ? tr('答完下面的问题，它才会开始') : card?.launch || target.state !== 'live' ? '' : card?.note || tr('这个终端里还没有 Agent 对话；Agent 起来后这里会接上')}
            </Text>
          }
        />
      )}
      {!!card?.approval && online && (
        <View style={{ marginHorizontal: 12, marginBottom: 10, padding: 14, gap: 10, borderRadius: 20, borderWidth: 1.5, borderColor: t.wait, backgroundColor: t.card }}>
          <Text style={{ color: t.wait, fontSize: 14, fontWeight: '500' }}>{tr('等你批准')}</Text>
          <CmdPreview text={ask.subject} style={{ fontFamily: mono, fontSize: 13, color: t.text, backgroundColor: t.well, borderRadius: 10, padding: 10, overflow: 'hidden' }} onLines={setAskLines} />
          {!!ask.note && (
            <Text numberOfLines={2} style={{ color: t.dim, fontSize: 13, lineHeight: 18 }}>
              {ask.note}
            </Text>
          )}
          <View style={{ flexDirection: 'row', gap: 8 }}>
            {answerButtons.map((b) =>
              b === 'allow' ? (
                <Btn tall key={b} primary label={tr('允许')} disabled={!settled.ready} onPress={() => settled.passes() && approve(machine, card, ask).catch((e) => oops(e.message))} />
              ) : b === 'deny' ? (
                <Btn tall key={b} label={tr('拒绝')} disabled={!settled.ready} onPress={() => settled.passes() && deny(machine, card, ask).catch((e) => oops(e.message))} />
              ) : (
                <Btn tall key={b} primary={b === 'whole'} label={b === 'whole' ? tr('看全文') : tr('详情')} onPress={() => router.push({ pathname: '/approve', params: { machine, terminal } })} />
              ),
            )}
          </View>
        </View>
      )}
      {m && card && <FirstAsk m={m} card={card} />}
      {!!view && (
        <WaitPanel
          key={JSON.stringify([machine, device, terminal, ...approvalScope(card)])}
          view={view} canKey={supports(m, 'keys') && !starting && !!card?.session && !!instance}
          reading={supports(m, 'keys') && !starting && !!card?.session && !instance}
          onKey={press} onTerminal={term.open}
        />
      )}
      <AfterLimit m={m} card={card} />
      {!!error && <Notice tone="danger" text={error} />}
      {m && card?.launch && online && <LaunchPanel m={m} device={device} card={card} onTerminal={term.open} />}
      {target.state !== 'live' ? (
        <EndedPanel m={m} target={target} draft={{ ...draftTarget, session: cardSession ?? null }} />
      ) : online && (card?.launch?.state === 'failed' || card?.launch?.state === 'exited') ? null : (card?.trust || card?.update) && online ? null :  m?.role && m.role !== 'full' && !supports(m, 'send') ? (
        <Notice text={m.role === 'view' ? tr('这台手机的权限是「只看」，不能发消息') : tr('这台手机的权限是「能答审批」，不能发消息')} />
      ) : (
        <Composer
          // Its own box per conversation: a link to another one must not bring these words along.
          key={activeKey}
          draftTarget={device ? draftTarget : undefined}
          agent={agent}
          model={card?.model}
          permission={livePerm.permission}
          permissionFull={livePerm.permissionFull}
          onOpenSheet={livePerm.probe}
          running={!!running}
          controls={card?.controls}
          canStop={!!displayedSession && !!displayedTurn && supports(m, 'stop')}
          offline={!online}
          suggestion={turnEnded && displayedSession && !pending.length && !outbox.length ? suggestion : null}
          onSend={send}
          question={answering ? instance : undefined}
          placeholder={answering ? tr('填写这道题的答案…') : view?.queued ? tr('给当前任务补充消息…') : undefined}
          canAttach={!answering && supports(m, 'image')}
          voiceOwner={() => {
            const current = getMachine(machine);
            if (!device || current?.link.device !== device) return null;
            const at = current.cards.find((c) => c.id === terminal);
            const same = at ? (at.session ?? null) === (card?.session ?? null) : current.status !== 'online';
            return same ? waitScope : null;
          }}
          onTranscribe={online && supports(m, 'transcribe') ? (audio) => transcribe(machine, audio, lang(), device) : undefined}
          canSteer={supports(m, 'steer') && steerable(card?.controls)}
          onError={showActionNotice}
          onStop={() => stop()}
          onUseSuggestion={() => suggestionStats.set(countUse)}
          onModel={!!displayedSession && supports(m, 'setmode') ? () => openMode('model') : undefined}
          onPermission={!!displayedSession && supports(m, 'setmode') ? () => openMode('permission') : undefined}
        />
      )}
      {displayedQueue && (
        <QueuedSheet
          texts={pending.filter((p) => queuedForNow(p, displayedTurn)).map(pendingText)}
          onSendNow={sendNow}
          onClose={closeQueue}
        />
      )}
      <TerminalSheet key={term.id} visible={term.visible} machine={machine} terminal={terminal} onClose={term.close} />
      {displayedMode && <ModeSheet
          machine={machine}
          terminal={terminal}
          target={displayedMode.target}
          kind={displayedMode.kind}
          effort={displayedMode.kind === 'model' && supports(m, 'effort') && hasEffort(card?.controls)}
          onClose={closeMode}
          onError={showModeError}
          onSync={displayedMode.kind === 'permission' ? livePerm.sync : undefined}
        />}
    </KeyboardSafe>
  );
}
