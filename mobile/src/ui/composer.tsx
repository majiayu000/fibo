// The composer: a big rounded card with the text on top and a row of small controls
// under it. The send key turns into stop while the Agent runs and nothing is typed.
// The + opens a sheet: take a photo or pick pictures (they wait as thumbnails above the text),
// and this conversation's permission. The row under the text keeps only +, the model and send.
// Two ways in, as Doubao has them (user, 2026-11-29: 「豆包是有两个状态的，一个是说话状态，另外一个是打字状态」):
// typing, with a mic key beside send; talking, where the box is one wide 「按住 说话」 bar and a
// keyboard key goes back. Holding the bar talks (holdtalk.tsx), letting go sends. The last one
// used is kept. Holding the empty text box no longer talks: nothing on it said it would.
import { type ComponentRef, useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { Image, Keyboard, Platform, Pressable, StyleSheet, Text, TextInput, View } from 'react-native';
import { AttachSheet } from './attachsheet';
import { useDictation } from './dictation';
import { useHold, VoiceGlow } from './holdtalk';
import { Icon } from './icons';
import { type How, STOP_AFTER_SEND_MS, stopCounts, whileBusy } from './busy';
import { useBottomOverKeyboard } from './keyboard';
import { noOutline } from './kit';
import { modelName } from './parse';
import { MAX_PICTURES, type Picture, pick } from './pictures';
import { sendSpoken } from './voiceSend';
import { useTheme } from './theme';
import { tr } from '../i18n';
import { remembered } from '../store/kv';
import type { AgentControls } from '../remote/hub';
import { type ChatDraft, type ChatDraftTarget, type DraftBody, type UpdateChatDraft, EMPTY_DRAFT, chatDraft, editDraftText, keepChatDraft, sendDraft, takeSavedDraft, useChatDraft } from '../store/chatDraft';

/** Talking or typing, the same in every box: the one picked last. */
const mode = remembered('composer.mode', { talk: false });

export function Composer({
  agent,
  model,
  level,
  permission,
  permissionFull,
  running,
  controls,
  canStop,
  offline,
  suggestion,
  onSend,
  onStop,
  onUseSuggestion,
  onModel,
  onPermission,
  onOpenSheet,
  canAttach,
  noPictures,
  canSteer,
  onError,
  kept,
  onKeep,
  recovered,
  onRecovered,
  draftTarget,
  onTranscribe,
  voiceOwner,
  question,
  placeholder,
  sendsEmpty,
  onResume,
}: {
  agent: string;
  /** What the computer says is on. */
  model?: string | null;
  /** How hard it was picked to think, beside the model; the new-session page says it. */
  level?: string;
  permission?: string | null;
  permissionFull?: boolean | null;
  /** Each tag opens what can be picked; a computer that cannot change them leaves it a fact. */
  onModel?: () => void;
  onPermission?: () => void;
  /** Fired when the + sheet opens so the caller can refresh live settings (e.g. Claude permission). */
  onOpenSheet?: () => void;
  running: boolean;
  controls?: AgentControls | null;
  canStop: boolean;
  offline: boolean;
  /** Tapping the suggested prompt sends it while the box is empty. */
  suggestion?: string | null;
  onSend: (text: string, pictures: Picture[], how?: How) => Promise<boolean>;
  /** It works and this computer and CLI can queue: a message sent then waits in the Agent's queue. */
  canSteer?: boolean;
  /** The computer keeps pictures (`image`) and is online; without it there is no +. */
  canAttach?: boolean;
  /** Why it takes none when the computer is there: the Agent about to start cannot. */
  noPictures?: string;
  onError?: (why: string) => void;
  onStop: () => void;
  onUseSuggestion?: () => void;
  /** A chat uses the shared draft, while a new session starts with `kept`. */
  draftTarget?: ChatDraftTarget;
  kept?: ChatDraft;
  onKeep?: (draft: ChatDraft) => void;
  /** More saved drafts, kept by the page; it lets go of them once one is taken into the box. */
  recovered?: DraftBody[];
  onRecovered?: () => void;
  /** The computer turns a recording into text, for a phone without its own recognizer. */
  onTranscribe?: (audio: string) => Promise<string>;
  /** A held recording belongs to this target through release and transcription. */
  voiceOwner: () => object | null;
  /** Wait instance of the displayed question. Never redirect an answer on a refresh. */
  question?: string;
  /** Said in the empty box instead of the conversation's own words (the new-session page). */
  placeholder?: string;
  /** Sending nothing means something: picking up the last conversation needs no words. */
  sendsEmpty?: boolean;
  /** The + also offers to pick up the last conversation here. */
  onResume?: () => void;
}) {
  const t = useTheme();
  const bottom = useBottomOverKeyboard();
  const [local, setLocal] = useState(kept ?? EMPTY_DRAFT);
  const latestLocal = useRef(local);
  const shared = useChatDraft(draftTarget);
  const { text: draft, pictures, saved: own, replyTo } = draftTarget ? shared : local;
  const saved = recovered?.length ? [...(own ?? []), ...recovered] : own;
  const update: UpdateChatDraft = (edit, reason) => {
    if (draftTarget) {
      keepChatDraft(draftTarget, edit, reason);
    } else {
      const next = edit(latestLocal.current);
      latestLocal.current = next;
      setLocal(next);
      onKeep?.(next);
    }
  };
  const setDraft = (text: string) => update((current) => editDraftText(current, text, question, offline));
  const offlineAnswer = offline && !!(question || replyTo);
  const setPictures = (edit: (pictures: Picture[]) => Picture[]) =>
    update((current) => ({ ...current, pictures: edit(current.pictures) }));
  const [choosing, setChoosing] = useState(false);
  const [picking, setPicking] = useState(false);
  const input = useRef<ComponentRef<typeof TextInput>>(null);
  const dictation = useDictation(onError, onTranscribe);
  const empty = !draft.trim() && !pictures.length && !sendsEmpty;
  const stop = running && canStop && empty;
  const how = running && canSteer ? 'queue' : undefined;
  const sending = useRef(0);
  // Just after a send, 停下 in the send key's place waits (STOP_AFTER_SEND_MS): a double tap must not stop the turn.
  const sentAt = useRef(0);
  const [justSent, setJustSent] = useState(false);
  const sentTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const focusTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(
    () => () => {
      clearTimeout(sentTimer.current);
      clearTimeout(focusTimer.current);
    },
    [],
  );
  const stopNow = () => {
    if (stopCounts(sentAt.current, Date.now())) onStop();
  };
  async function go(suggested?: string) {
    const text = suggested ?? draft;
    if (!text.trim() && !pictures.length && !sendsEmpty) return;
    if (draftTarget?.session && !question && !suggested) {
      // sendDraft clears this exact draft synchronously. Ignore a second tap
      // on the old button, but let sendOrKeep order the next draft behind it.
      if (chatDraft(draftTarget) !== shared) return;
    } else if (sending.current) return;
    // An ordinary draft has no replyTo. Opening a question cannot turn it into an answer.
    if (replyTo !== question && text.trim()) {
      onError?.(tr('问题已变化，原答案已保留。请核对并编辑后再发送。'));
      return;
    }
    sending.current++;
    dictation.cancel();
    sentAt.current = Date.now();
    setJustSent(true);
    clearTimeout(sentTimer.current);
    sentTimer.current = setTimeout(() => setJustSent(false), STOP_AFTER_SEND_MS);
    try {
      if (suggested) onUseSuggestion?.();
      await sendDraft(update, { text, pictures, replyTo: question }, () => onSend(text.trim(), pictures, how));
    } catch (error) {
      onError?.((error as Error).message);
    } finally {
      sending.current--;
    }
  }
  // Hold-to-talk sends only the spoken words, keeping any unsent draft in the box intact.
  async function goSpoken(spoken: string) {
    if (!spoken.trim()) return;
    if (sending.current) {
      // Said while the last one is still on its way: kept in the box, never dropped.
      await sendSpoken(update, spoken, async () => false, question);
      onError?.(tr('上一条还在发送，刚说的话已放进输入框'));
      return;
    }
    sending.current++;
    dictation.cancel();
    sentAt.current = Date.now();
    setJustSent(true);
    clearTimeout(sentTimer.current);
    sentTimer.current = setTimeout(() => setJustSent(false), STOP_AFTER_SEND_MS);
    try {
      await sendSpoken(update, spoken, (clean) => onSend(clean, [], how), question);
    } catch (error) {
      onError?.((error as Error).message);
    } finally {
      sending.current--;
    }
  }
  const hold = useHold(dictation, {
    owner: voiceOwner,
    said: (text) => void goSpoken(text),
    nothing: () => onError?.(tr('没听清，按住再说一次')),
  });
  const talkPicked = useSyncExternalStore(mode.subscribe, () => mode.get().talk);
  const canTalk = dictation.can && !offlineAnswer;
  const talking = canTalk && talkPicked;
  function switchTo(talk: boolean) {
    mode.set({ talk });
    clearTimeout(focusTimer.current);
    if (talk) Keyboard.dismiss();
    else focusTimer.current = setTimeout(() => input.current?.focus(), 50);
  }
  async function add(from: 'camera' | 'library') {
    setChoosing(false);
    setPicking(true);
    try {
      const got = await pick(from, MAX_PICTURES - pictures.length);
      if (got) setPictures((p) => [...p, ...got].slice(0, MAX_PICTURES));
    } catch (e) {
      onError?.((e as Error).message);
    } finally {
      setPicking(false);
    }
  }
  const disabled = stop ? justSent : empty || picking || offlineAnswer;
  // The + opens pictures and this conversation's settings: shown when either is there.
  const sheetable = !!canAttach || pictures.length > 0 || !!permission || !!onPermission || !!onResume;
  return (
    <View style={[s.card, { borderColor: t.line, backgroundColor: t.card, marginBottom: bottom + 8, shadowColor: '#000' }, hold.shown && s.under]}>
      {hold.shown && <VoiceGlow hold={hold} dictation={dictation} letGo={tr('松手发送，上移取消')} style={{ left: -13, right: -13, bottom: -(bottom + 9) }} />}
      <View style={[s.body, hold.shown && { opacity: 0 }]}>
      {!!saved?.length && (
        <Pressable
          accessibilityRole="button"
          disabled={picking}
          onPress={() => {
            update((current) => takeSavedDraft({ ...current, saved }));
            onRecovered?.();
          }}
          style={({ pressed }) => [s.suggestion, { backgroundColor: t.well, opacity: picking ? 0.35 : pressed ? 0.6 : 1 }]}
        >
          <Text style={{ color: t.text, fontSize: 13 }}>{tr('取回保留的草稿（{n}）', { n: saved.length })}</Text>
        </Pressable>
      )}
      {!!suggestion && !draft && !pictures.length && !picking && !justSent && (
        <Pressable
          accessibilityRole="button"
          accessibilityLabel={tr('发送建议：{s}', { s: suggestion })}
          onPress={() => go(suggestion)}
          style={({ pressed }) => [s.suggestion, { backgroundColor: t.well }, pressed && { opacity: 0.6 }]}
        >
          <Text style={{ color: t.act, fontSize: 12 }}>{tr('发送建议')}</Text>
          <Text style={{ color: t.text, fontSize: 14, lineHeight: 19, flexShrink: 1 }}>
            {suggestion}
          </Text>
        </Pressable>
      )}
      {pictures.length > 0 && (
        <View style={s.pictures}>
          {pictures.map((p, i) => (
            <View key={p.uri}>
              <Image source={{ uri: p.uri }} style={[s.thumb, { backgroundColor: t.well }]} accessibilityLabel={tr('第 {n} 张图片', { n: i + 1 })} />
              <Pressable
                accessibilityRole="button"
                accessibilityLabel={tr('去掉第 {n} 张图片', { n: i + 1 })}
                hitSlop={8}
                onPress={() => setPictures((all) => all.filter((x) => x !== p))}
                style={[s.unpick, { backgroundColor: t.text }]}
              >
                <Icon name="close" size={10} width={2.6} color={t.card} />
              </Pressable>
            </View>
          ))}
        </View>
      )}
      {talking ? (
        <View
          {...hold.handlers}
          accessibilityRole="button"
          accessibilityLabel={tr('按住说话')}
          style={[s.talk, { backgroundColor: t.well }]}
        >
          <Text style={{ color: t.text, fontSize: 16, fontWeight: '600', letterSpacing: 2 }}>{tr('按住 说话')}</Text>
        </View>
      ) : (
        <TextInput
          ref={input}
          value={draft}
          onChangeText={setDraft}
          placeholder={placeholder ?? (offline ? tr('电脑没连上，写的话会在重连后发送') : running ? tr(whileBusy(controls, how).placeholder) : tr('回复，或者让它接着做…'))}
          placeholderTextColor={t.dim}
          multiline
          numberOfLines={Platform.OS === 'web' ? 1 : undefined}
          style={[s.input, { color: t.text }, noOutline]}
          accessibilityLabel={question ? tr('填写答案') : tr('给 Agent 发消息')}
        />
      )}
      <View style={s.bar}>
        {sheetable && (
          <Pressable
            accessibilityRole="button"
            accessibilityLabel={tr('添加图片和这个对话的设置')}
            disabled={picking}
            onPress={() => {
              setChoosing(true);
              onOpenSheet?.();
            }}
            style={({ pressed }) => [s.round, { backgroundColor: t.well, opacity: picking ? 0.35 : pressed ? 0.6 : 1 }]}
          >
            <Icon name="plus" size={17} width={2.2} color={t.text} />
          </Pressable>
        )}
        {(!!model || !!agent) && (
          <Pressable
            disabled={!onModel}
            onPress={onModel}
            accessibilityRole={onModel ? 'button' : undefined}
            accessibilityLabel={tr('模型：{m}', { m: (model ? modelName(model) : agent) + (level ? ` · ${level}` : '') })}
            style={({ pressed }) => [s.model, !!level && s.levelled, { backgroundColor: t.well }, pressed && { opacity: 0.6 }]}
          >
            <Text numberOfLines={1} style={{ color: t.text, fontSize: 13, flexShrink: 1, flexGrow: 1, textAlign: level ? 'left' : 'center' }}>
              {model ? modelName(model) : agent}
            </Text>
            {/* On narrow screens the effort gets its own line before it can be clipped. */}
            {!!level && <Text style={{ color: t.dim, fontSize: 12, flexGrow: 1, flexShrink: 1, textAlign: 'center' }}>{level}</Text>}
          </Pressable>
        )}
        <View style={s.space} />
        {canTalk && (
          <Pressable
            accessibilityRole="button"
            accessibilityLabel={talking ? tr('打字') : tr('说话')}
            onPress={() => switchTo(!talking)}
            hitSlop={6}
            style={({ pressed }) => [s.round, { backgroundColor: t.well }, pressed && { opacity: 0.6 }]}
          >
            <Icon name={talking ? 'keyboard' : 'mic'} size={18} width={1.9} color={t.text} />
          </Pressable>
        )}
        {running && canStop && !empty && (
          <Pressable accessibilityRole="button" accessibilityLabel={tr('停下')} onPress={onStop} style={({ pressed }) => [s.send, { borderWidth: 1, borderColor: t.line, backgroundColor: t.card }, pressed && { opacity: 0.6 }]}>
            <Icon name="stop" size={14} width={2.4} color={t.text} />
          </Pressable>
        )}
        <Pressable
          accessibilityRole="button"
          accessibilityLabel={stop ? tr('停下') : question ? tr('提交答案') : tr('发送')}
          disabled={disabled}
          onPress={() => (stop ? stopNow() : go())}
          style={({ pressed }) => [
            s.send,
            { backgroundColor: t.act, opacity: disabled ? 0.35 : pressed ? 0.7 : 1 },
          ]}
        >
          <Icon name={stop ? 'stop' : 'up'} size={stop ? 14 : 16} width={2.4} color={t.onAct} />
        </Pressable>
      </View>
      {choosing && (
        <AttachSheet
          onClose={() => setChoosing(false)}
          pictures={canAttach ? (pictures.length >= MAX_PICTURES ? tr('已经选了 {n} 张，发出去再加', { n: MAX_PICTURES }) : null) : pictures.length ? noPictures ?? tr('电脑没连上，图片要连上后才能发') : undefined}
          onCamera={() => add('camera')}
          onLibrary={() => add('library')}
          permission={permission}
          permissionFull={permissionFull}
          onResume={
            onResume &&
            (() => {
              setChoosing(false);
              onResume();
            })
          }
          onPermission={
            onPermission &&
            (() => {
              setChoosing(false);
              onPermission();
            })
          }
        />
      )}
      </View>
    </View>
  );
}

const s = StyleSheet.create({
  card: {
    marginHorizontal: 12,
    borderWidth: 1,
    borderRadius: 24,
    paddingTop: 12,
    paddingHorizontal: 12,
    paddingBottom: 10,
    gap: 10,
    shadowOpacity: 0.06,
    shadowRadius: 12,
    shadowOffset: { width: 0, height: 8 },
  },
  // The card steps aside while the glow is up, as Doubao's box does.
  under: { borderColor: 'transparent', backgroundColor: 'transparent', shadowOpacity: 0 },
  body: { gap: 10 },
  talk: { height: 48, borderRadius: 16, alignItems: 'center', justifyContent: 'center' },
  suggestion: { flexDirection: 'row', alignItems: 'center', alignSelf: 'flex-start', maxWidth: '100%', gap: 8, borderRadius: 14, paddingHorizontal: 10, paddingVertical: 6 },
  input: { fontSize: 15, minHeight: 24, maxHeight: 140, paddingHorizontal: 4, paddingVertical: 2 },
  bar: { flexDirection: 'row', alignItems: 'center', gap: 8 },
  round: { width: 36, height: 36, borderRadius: 18, alignItems: 'center', justifyContent: 'center' },
  model: { minHeight: 36, borderRadius: 18, paddingHorizontal: 14, flexDirection: 'row', alignItems: 'center', flexGrow: 1, flexShrink: 1 },
  levelled: { paddingHorizontal: 8, flexWrap: 'wrap', columnGap: 8 },
  // Takes back the row's gap on one side: with nothing to spare it is no wider than one gap.
  space: { flex: 1, marginLeft: -8 },
  pictures: { flexDirection: 'row', flexWrap: 'wrap', gap: 8, paddingTop: 4, paddingRight: 4 },
  thumb: { width: 56, height: 56, borderRadius: 12 },
  unpick: { position: 'absolute', top: -5, right: -5, width: 18, height: 18, borderRadius: 9, alignItems: 'center', justifyContent: 'center' },
  send: { width: 44, height: 44, borderRadius: 22, alignItems: 'center', justifyContent: 'center' },
});
