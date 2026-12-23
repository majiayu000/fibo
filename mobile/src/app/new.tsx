// A new task: pick the computer, the directory and the Agent, write what it should do;
// the computer opens a new tab running that Agent with it as the first message. Or pick
// up the last conversation there: then what you write is optional, its next message.
// What it should do is written in the same box as a conversation's (composer.tsx), typed or held
// to talk, and sending starts it (user, 2026-11-29: 「它和我们的正常的输入方式不太一样，它就是搞成了两套了」).
// The space its tab goes in is shown and sent, so it never lands somewhere unsaid; the
// Pictures picked here go with the first message, on a computer that says it takes them.
import { router, useFocusEffect } from 'expo-router';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Pressable, ScrollView, StyleSheet, Text, View } from 'react-native';
import { confirm, oops } from '@/actions';
import { lang, tr } from '@/i18n';
import { getMachine, refresh, remote, speaksV2, supports, transcribe as transcribeAudio, useHub, write } from '@/remote/hub';
import { requestId, UnknownWrite } from '@/remote/named';
import { useAgentChoices } from '@/remote/useAgentChoices';
import { getDraft, keepFailed, resetDraft, setDraft, useDraft } from '@/store/draft';
import { rememberSent } from '@/store/sentPictures';
import { cannotSend, LEGACY, modelLabel, pickAgent, pickedEffort, pickModel } from '@/ui/agentPick';
import { Composer } from '@/ui/composer';
import { Icon } from '@/ui/icons';
import { Label, Nav, Notice, Switch, mono } from '@/ui/kit';
import type { Picture } from '@/ui/pictures';
import { KeyboardSafe } from '@/ui/keyboard';
import { NEW_TASK_LAYOUT } from '@/ui/newTaskLayout';
import { SpaceField } from '@/ui/spacefield';
import { StartSheet } from '@/ui/startsheet';
import { addSpaceAsk, ignoredPick, landing, pickSpace, worktreeFolderInSpace } from '@/ui/spaces';
import { tilde } from '@/ui/status';
import { ago, useTheme } from '@/ui/theme';

// A request whose receipt was lost can still be running on the computer.
// Keep its exact draft and uploaded paths in memory while this app is open.
const worktreeRequests = new Map<string, { request: string; images: string[]; at: number }>();
const RECEIPT_LIFETIME_MS = 24 * 60 * 60 * 1000; // REQUEST_KEPT_SECS on the host.

export default function NewTask() {
  const t = useTheme();
  const { machines } = useHub();
  const draft = useDraft();
  const [picking, setPicking] = useState(false);
  const [choosing, setChoosing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState('');
  const [worktreeScope, setWorktreeScope] = useState<string>();
  const lastLookup = useRef(0);
  const online = machines.filter((m) => m.status === 'online');
  const previous = machines.find((x) => x.id === draft.machine);
  const chosen = previous?.link.device === draft.device ? previous : undefined;
  const m = draft.machine ? chosen : online[0] ?? machines[0];
  const { choices, failed: agentsUnread } = useAgentChoices(m);
  // Never the one picked for another computer that this one cannot start.
  const agent = choices ? pickAgent(choices, draft.agent) : undefined;
  const agentName = agent ? (choices === LEGACY && m?.agentNames?.[agent.id]) || agent.name : '…';
  // A conversation picked back up keeps the model it had.
  const models = !!agent?.models?.length && supports(m, 'openmodel') && !(m && draft.resume);
  const model = models ? pickModel(agent, draft.model)?.key : undefined;
  const effort = models ? pickedEffort(agent, draft.model, draft.effort) : undefined;
  const needsComputer = !m && machines.length > 0;
  const transcribe = m && supports(m, 'transcribe') ? (audio: string) => transcribeAudio(m.id, audio, lang(), m.link.device) : undefined;
  const keep = useCallback((d: { text: string }) => {
    if (d.text !== getDraft().prompt) setDraft({ prompt: d.text });
  }, []);

  const selectedMachine = m?.id;
  const device = m?.link.device;
  const resume = m ? draft.resume : undefined;
  const resumeId = resume?.id;
  useEffect(() => {
    if (selectedMachine && !draft.machine) setDraft({ machine: selectedMachine, device });
  }, [selectedMachine, device, draft.machine]);

  const able = supports(m, 'open') && speaksV2(m);
  const spaces = m?.spaceList ?? [];
  const land = landing(spaces, draft.space, draft.cwd);
  // No directory picked: the space's own folder, as a new tab in that space opens there.
  const cwd = m ? draft.cwd || land.space?.cwd || undefined : undefined;
  const spaceId = land.space?.id;
  const worktreeTarget = cwd && land.space && worktreeFolderInSpace(land.space.cwd, cwd)
    ? JSON.stringify([selectedMachine, device, spaceId, cwd])
    : undefined;
  const worktree = !resumeId && worktreeScope !== undefined && worktreeScope === worktreeTarget;
  const canWorktree = able && !resumeId && !!worktreeTarget && supports(m, 'openworktree');
  const form = useMemo(() => ({ machine: selectedMachine, device, cwd: draft.cwd, space: draft.space, agent: draft.agent, model: draft.model, effort: draft.effort, resumeId, worktree }),
    [selectedMachine, device, draft.cwd, draft.space, draft.agent, draft.model, draft.effort, resumeId, worktree]);
  const voice = useMemo(() => ({ form, cwd, spaceId }), [form, cwd, spaceId]);
  const visit = useRef<{ form: typeof form } | null>(null);
  const canResume = able && !!cwd && supports(m, 'lastsession') && !!agent?.last;
  // Older computers start the task without them: no button there rather than lost pictures.
  const canPicture = able && supports(m, 'openimages') && supports(m, 'image') && !!agent?.images;
  /** What stops it starting, said above the box: a send that does nothing says nothing. */
  const missing = busy
    ? ''
    : !m
      ? needsComputer
        ? (previous ? tr('选中电脑的配对已更改，请重新选择。') : tr('选中的电脑已移除，请重新选择。'))
        : tr('先在「我的」里配对一台电脑')
      : m.status !== 'online'
        ? tr('电脑没连上')
        : !able
          ? tr('这台电脑的 Fibo 还不能开新会话')
          : !cwd
            ? tr('先选一个目录')
            : !choices
              ? tr('正在读这台电脑有哪些 Agent…')
              : !agent
                ? tr('这台电脑上没有能从手机开的 Agent')
                : '';

  // Another directory, Agent or computer: another 「上次」.
  useEffect(() => {
    lastLookup.current++;
    setNote('');
    if (getDraft().resume) setDraft({ resume: undefined });
  }, [cwd, draft.cwd, draft.agent, agent?.id, draft.machine, draft.space]);
  useFocusEffect(useCallback(() => {
    visit.current = { form };
    return () => {
      visit.current = null;
      lastLookup.current++;
    };
  }, [form]));

  function currentForm(started: typeof visit.current) {
    if (!started || visit.current !== started || started.form !== form || !form.machine) return false;
    const now = getDraft();
    return now.machine === form.machine && now.device === form.device && now.cwd === form.cwd && now.space === form.space
      && now.agent === form.agent && now.model === form.model && now.effort === form.effort && now.resume?.id === form.resumeId
      && getMachine(form.machine)?.link.device === form.device;
  }

  function voiceOwner() {
    if (!form.machine || !currentForm(visit.current)) return null;
    const space = landing(getMachine(form.machine)?.spaceList ?? [], form.space, form.cwd).space;
    return space?.id === voice.spaceId && (form.cwd || space?.cwd || undefined) === voice.cwd ? voice : null;
  }

  /** Finds the last conversation here. One still running is not opened again: you go to it. */
  async function findLast() {
    const r = m ? remote(m.id) : null;
    if (!m || !r || !cwd || !agent || busy) return;
    const lookup = ++lastLookup.current;
    const current = () => {
      const chosen = getDraft();
      return lookup === lastLookup.current && chosen.machine === m.id && chosen.device === m.link.device
        && chosen.cwd === draft.cwd && chosen.agent === draft.agent && chosen.space === draft.space
        && getMachine(m.id)?.link.device === m.link.device;
    };
    setNote('');
    try {
      const { session: found } = await r.request<{ session?: { id: string; title: string; updated: number; terminal?: string | null } | null }>('lastsession', { cwd, agent: agent.id });
      if (!current()) return;
      if (!found) setNote(tr('这个目录里没有 {agent} 的旧对话', { agent: agentName }));
      else if (found.terminal) router.replace({ pathname: '/chat', params: { machine: m.id, terminal: found.terminal } });
      else setDraft({ resume: { id: found.id, title: found.title, updated: found.updated } });
    } catch (e) {
      if (current()) setNote((e as Error).message);
    }
  }

  /** The box's send, or letting go of a hold: false gives the words back to the box. */
  async function start(prompt: string, pictures: Picture[]): Promise<boolean> {
    if (!m || !cwd || !agent || missing) {
      oops(missing || tr('先选一个目录'));
      return false;
    }
    const refused = cannotSend({ ...agent, name: agentName }, { text: prompt, pictures: pictures.length, resuming: !!draft.resume, canPicture });
    if (refused) {
      oops(refused);
      return false;
    }
    const started = visit.current;
    if (!currentForm(started)) return false;
    const promptAtStart = getDraft().prompt;
    const worktreeKey = worktree ? JSON.stringify([worktreeTarget, agent.id, model, effort, prompt, pictures.map((p) => p.uri)]) : undefined;
    lastLookup.current++;
    setBusy(true);
    try {
      const space = land.space?.id;
      let receipt = worktreeKey === undefined ? undefined : worktreeRequests.get(worktreeKey);
      if (receipt && Date.now() - receipt.at >= RECEIPT_LIFETIME_MS) {
        throw new UnknownWrite(tr('这次 worktree 的请求已超过查询期限，请先检查工作区'));
      }
      const images = receipt?.images ?? [];
      if (!receipt) {
        for (const p of pictures) {
          images.push((await write<{ path: string }>(m.id, 'image', { data: p.base64 }, { device })).path);
        }
      }
      if (worktree && !currentForm(started)) throw new Error(tr('创建前离开了这一页'));
      if (worktreeKey !== undefined && !receipt) {
        receipt = { request: requestId(), images, at: Date.now() };
        worktreeRequests.set(worktreeKey, receipt);
      }
      const where = { ...(space ? { space } : {}), ...(images.length ? { images } : {}) };
      const fields = draft.resume
        ? { resume: draft.resume.id, ...where, ...(prompt ? { prompt } : {}) }
        : { cwd, agent: agent.id, ...(model ? { model } : {}), ...(effort ? { effort } : {}), prompt, ...where, ...(receipt ? { worktree: true, request: receipt.request } : {}) };
      const ok = await write<{ terminal?: string; space?: string }>(m.id, 'open', fields, { device, ...(worktree ? { capability: 'openworktree' } : model || effort ? { capability: 'openmodel' } : {}) });
      if (worktreeKey !== undefined) worktreeRequests.delete(worktreeKey);
      if (ok?.terminal && images.length) rememberSent(m.id, ok.terminal, draft.resume?.id ?? null, images, pictures);
      await refresh(m.id);
      if (!currentForm(started) || getDraft().prompt !== promptAtStart) return true;
      const ignored = ignoredPick(spaces, space, cwd, ok ?? {});
      resetDraft();
      setWorktreeScope(undefined);
      if (ignored) oops(ignored);
      if (ok?.terminal) router.replace({
        pathname: '/chat',
        params: { machine: m.id, terminal: ok.terminal, ...(draft.resume ? {} : { newConversation: '1' }) },
      });
      else router.back();
      return true;
    } catch (e) {
      if (worktreeKey !== undefined && !(e instanceof UnknownWrite)) worktreeRequests.delete(worktreeKey);
      // The old composer must not restore this attempt into the newly selected form.
      if (!currentForm(started)) {
        keepFailed({ text: prompt, pictures });
        oops(tr('刚才的新任务没有确认创建成功：{why}。写的内容可以在新任务页取回', { why: (e as Error).message }));
        return true;
      }
      oops((e as Error).message);
      return false;
    } finally {
      setBusy(false);
    }
  }

  async function addSpace(path: string) {
    const started = visit.current;
    if (!m || !currentForm(started)) return;
    const ask = addSpaceAsk(path);
    if (!(await confirm(ask.title, ask.detail, ask.ok)) || !currentForm(started)) return;
    try {
      const made = await write<{ id?: string }>(m.id, 'addspace', { path }, { device });
      await refresh(m.id);
      if (made?.id && currentForm(started)) setDraft({ space: made.id });
    } catch (e) {
      if (currentForm(started)) oops((e as Error).message);
    }
  }

  return (
    <KeyboardSafe style={{ backgroundColor: t.bg }}>
      <Nav close big title={tr('新会话')} sub={agent ? tr('在电脑上开一个新终端，运行 {agent}', { agent: agentName }) : tr('在电脑上开一个新终端，运行 Agent')} />
      <ScrollView style={NEW_TASK_LAYOUT.scroll} contentContainerStyle={NEW_TASK_LAYOUT.scrollContent} keyboardShouldPersistTaps="handled" keyboardDismissMode="interactive">
        <View style={s.field}>
          <Label>{tr('电脑')}</Label>
          <Pressable onPress={() => setPicking(!picking)} style={[s.sel, { backgroundColor: t.card, borderColor: t.line }]}>
            <View style={[s.dot, { backgroundColor: m?.status === 'online' ? t.ok : t.dim }]} />
            <Text style={[s.selText, { color: t.text }]}>{m?.name || (needsComputer ? tr('选一台电脑') : tr('还没有配对电脑'))}</Text>
            <View style={{ marginLeft: 'auto', transform: [{ rotate: picking ? '90deg' : '0deg' }] }}>
              <Icon name="right" size={14} width={2} color={t.dim} />
            </View>
          </Pressable>
          {picking &&
            machines.map((x) => (
              <Pressable
                key={x.id}
                onPress={() => {
                  setDraft({ machine: x.id, device: x.link.device, cwd: undefined, about: undefined, space: undefined, resume: undefined });
                  setPicking(false);
                }}
                style={[s.sel, { backgroundColor: t.bg, borderColor: x.id === m?.id ? t.focus : t.line }]}
              >
                <View style={[s.dot, { backgroundColor: x.status === 'online' ? t.ok : t.dim }]} />
                <Text style={[s.selText, { color: t.text }]}>{x.name || tr('电脑')}</Text>
                <Text style={{ marginLeft: 'auto', color: t.dim, fontSize: 13 }}>{x.status === 'online' ? tr('在线') : tr('不在线')}</Text>
              </Pressable>
            ))}
        </View>
        {m && (
          <SpaceField
            key={JSON.stringify([m.id, device])}
            spaces={spaces}
            land={land}
            cwd={draft.cwd}
            canAdd={supports(m, 'addspace')}
            onAdd={addSpace}
            onPick={(x) => {
              const p = pickSpace(x, draft.cwd);
              setDraft({ space: p.space, cwd: p.cwd, ...(p.reset && { about: undefined }) });
            }}
          />
        )}
        <View style={s.field}>
          <Label>{tr('目录')}</Label>
          <Pressable
            disabled={!m}
            onPress={() => m && router.push({ pathname: '/dirs', params: { machine: m.id, ...(cwd && { at: cwd, device: m.link.device }) } })}
            style={[s.sel, { minHeight: 56, height: undefined, paddingVertical: 8, backgroundColor: t.card, borderColor: t.line }]}
          >
            <Icon name="folder" size={20} color={t.dim} />
            <View style={{ flex: 1, gap: 2 }}>
              <Text numberOfLines={1} ellipsizeMode="head" style={{ fontFamily: mono, fontSize: 15, color: cwd ? t.text : t.dim }}>
                {cwd ? tilde(cwd) : tr('选一个文件夹')}
              </Text>
              {!!m && !!draft.about && <Text style={{ fontSize: 12, color: t.dim }}>{draft.about}</Text>}
              {!draft.cwd && !!cwd && <Text style={{ fontSize: 12, color: t.dim }}>{tr('空间「{name}」的文件夹，点这里换', { name: land.space?.name })}</Text>}
            </View>
            <Icon name="right" size={14} width={2} color={t.dim} />
          </Pressable>
        </View>
        {(canWorktree || worktree) && (
          <View style={[s.sel, { backgroundColor: t.card, borderColor: t.line }]}>
            <Text style={[s.selText, { color: t.text, flex: 1 }]}>{tr('在新 worktree 里打开')}</Text>
            <Switch
              on={worktree}
              onChange={(on) => setWorktreeScope(on ? worktreeTarget : undefined)}
              label={tr('在新 worktree 里打开')}
              disabled={busy}
            />
          </View>
        )}
        {!!resume && (
          <View style={[s.resume, { backgroundColor: t.card, borderColor: t.line }]}>
            <View style={{ flex: 1, gap: 2 }}>
              <Text style={{ fontSize: 12, color: t.dim }}>{tr('接着上次的对话 · {when}', { when: ago(resume.updated) })}</Text>
              <Text numberOfLines={2} style={{ fontSize: 15, color: t.text }}>
                {resume.title}
              </Text>
            </View>
            <Pressable onPress={() => setDraft({ resume: undefined })} style={[s.clear, { backgroundColor: t.well }]} accessibilityLabel={tr('不接着这段对话')}>
              <Icon name="close" size={12} width={2.4} color={t.text} />
            </Pressable>
          </View>
        )}
        {!!note && <Notice text={note} />}
        {agentsUnread && <Notice text={tr('没读到这台电脑有哪些 Agent，先只能选 Claude Code 和 Codex')} />}
        {!!missing && <Notice text={missing} />}
        {busy && <Notice text={tr('正在打开…')} />}
        {!missing && !busy && (
          <Text style={{ textAlign: 'center', fontSize: 12, color: t.dim }}>
            {land.space ? tr('电脑上「{name}」里会出现一个新标签页，回到电脑前可以直接接着用', { name: land.space.name }) : tr('电脑上会出现一个新标签页，你回到电脑前可以直接接着用')}
          </Text>
        )}
      </ScrollView>
      <View style={NEW_TASK_LAYOUT.footer}>
        <Composer
          agent={agentName}
          // As a conversation's tag: the model, once the computer says which.
          model={models ? modelLabel(agent, draft.model) : undefined}
          level={effort}
          // Only the two there always were: a tap on the name is the other one.
          onModel={choices === LEGACY ? () => setDraft({ agent: agent?.id === 'claude' ? 'codex' : 'claude' }) : choices ? () => setChoosing(true) : undefined}
          running={false}
          canStop={false}
          offline={false}
          onStop={() => undefined}
          onSend={start}
          onError={oops}
          canAttach={canPicture}
          noPictures={agent && !agent.images ? tr('{agent} 开新任务时不能带图片，请去掉图片或换一个 Agent', { agent: agentName }) : undefined}
          onResume={canResume && !resume ? findLast : undefined}
          sendsEmpty={!!resume}
          placeholder={resume ? (agent?.last_message === false ? tr('留空打开，进对话后再说') : tr('接着说什么（可以不写）')) : tr('要它做什么…')}
          kept={{ text: draft.prompt, pictures: [] }}
          onKeep={keep}
          recovered={draft.failed}
          onRecovered={() => setDraft({ failed: undefined })}
          onTranscribe={transcribe}
          voiceOwner={voiceOwner}
        />
      </View>
      {choosing && !!choices && (
        <StartSheet
          choices={choices}
          agent={models ? agent : agent && { ...agent, models: [] }}
          model={model}
          effort={effort}
          onAgent={(id) => id !== agent?.id && setDraft({ agent: id, model: undefined, effort: undefined })}
          onModel={(key) => setDraft({ model: key })}
          onEffort={(level) => setDraft({ effort: level })}
          onClose={() => setChoosing(false)}
        />
      )}
    </KeyboardSafe>
  );
}

const s = StyleSheet.create({
  field: { gap: 6 },
  sel: { height: 48, borderRadius: 12, borderWidth: 1, flexDirection: 'row', alignItems: 'center', gap: 10, paddingHorizontal: 14 },
  selText: { fontSize: 15, fontWeight: '500' },
  dot: { width: 8, height: 8, borderRadius: 4 },
  resume: { flexDirection: 'row', alignItems: 'center', gap: 10, borderWidth: 1, borderRadius: 14, padding: 14 },
  clear: { width: 28, height: 28, borderRadius: 14, alignItems: 'center', justifyContent: 'center' },
});
