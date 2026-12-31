// Where the box is while a conversation can be written to: here, why it cannot, in the
// computer's words, and the ways on. And an Agent that was asked for and is not up.
import { router, useFocusEffect } from 'expo-router';
import { useCallback, useRef, useState } from 'react';
import { Text, View } from 'react-native';
import { oops, setSpaceQuiet } from '../actions';
import { hostWords, tr } from '../i18n';
import { type Card, type Machine, getMachine, refresh, supports, write } from '../remote/hub';
import { type ChatDraftTarget, moveChatDraft, useChatDraft } from '../store/chatDraft';
import { getDraft, keepFailed, setDraft } from '../store/draft';
import type { Target } from './chatTarget';
import { closedWords } from './chatWords';
import { cardTitle } from './format';
import { Btn } from './kit';
import { launchTrouble } from './others';
import { useTheme } from './theme';

function Panel({ text, more, tone, children }: { text: string; more?: string; tone?: string; children?: React.ReactNode }) {
  const t = useTheme();
  return (
    <View style={{ marginHorizontal: 12, marginBottom: 10, padding: 14, gap: 10, borderRadius: 20, borderWidth: 1, borderColor: tone ?? t.line, backgroundColor: t.card }}>
      <Text accessibilityLiveRegion="polite" style={{ color: t.text, fontSize: 15, lineHeight: 21 }}>{text}</Text>
      {!!more && <Text selectable numberOfLines={8} style={{ color: t.dim, fontSize: 13, lineHeight: 19 }}>{more}</Text>}
      {children && <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: 8 }}>{children}</View>}
    </View>
  );
}

/** Not `live`: ended, its space put aside, or a terminal that has gone. */
export function EndedPanel({ m, target, draft }: { m?: Machine; target: Target; draft: ChatDraftTarget }) {
  const [busy, setBusy] = useState(false);
  const visit = useRef<symbol | null>(null);
  useFocusEffect(useCallback(() => {
    visit.current = Symbol();
    return () => { visit.current = null; };
  }, []));
  const { text, pictures } = useChatDraft(draft);
  const { other, aside, taken, session } = target;
  const online = m?.status === 'online';
  if (!m || (!online && !other)) return null;
  async function run(f: () => Promise<unknown>) {
    setBusy(true);
    try {
      await f();
    } catch (e) {
      oops((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  if (aside) {
    return (
      <Panel text={tr('「{name}」先不管了，里面的对话不在手机上列出。这段对话没有关。', { name: aside.name })}>
        {online && supports(m, 'spacequiet') && (
          <Btn primary disabled={busy} label={tr('接着管')} onPress={() => void run(() => setSpaceQuiet(m.id, aside.id, false))} />
        )}
      </Panel>
    );
  }
  async function resume() {
    const started = visit.current;
    if (!m || !session || !started) return;
    // Its answer names the terminal it is in now: a new one, or the one it still runs in.
    const ok = await write<{ terminal?: string }>(m.id, 'open', { resume: session }, { device: draft.device });
    if (!ok?.terminal || getMachine(m.id)?.link.device !== draft.device) return;
    moveChatDraft(draft, { ...draft, terminal: ok.terminal, session });
    void refresh(m.id, ok.terminal);
    if (visit.current === started) router.replace({ pathname: '/chat', params: { machine: m.id, terminal: ok.terminal, session } });
  }
  const can = online && !!other?.resumable && supports(m, 'open');
  const unsent = !!text || pictures.length > 0;
  return (
    <Panel text={closedWords(target, m, can)} more={unsent ? (can ? tr('没发的话还留着，接着聊时带过去：{text}', { text }) : tr('没发的话还留着：{text}', { text })) : undefined}>
      {can && <Btn primary disabled={busy} label={tr('接着聊')} onPress={() => void run(resume)} />}
      {taken && <Btn label={tr('去看这个终端里的「{title}」', { title: cardTitle(taken) })} onPress={() => {
        visit.current = null;
        router.replace({ pathname: '/chat', params: { machine: m.id, terminal: taken.id, session: taken.session ?? undefined } });
      }} />}
    </Panel>
  );
}

/** The Agent this terminal was opened to start is not up: what the computer knows, and the
 *  words it was given, which would otherwise be gone. */
export function LaunchPanel({ m, device, card, onTerminal }: { m: Machine; device?: string; card: Card; onTerminal: () => void }) {
  const t = useTheme();
  const { launch } = card;
  if (!launch) return null;
  const words = launch.prompt?.trim();
  const over = launch.state === 'failed' || launch.state === 'exited';
  function again() {
    if (!launch || !words) return;
    const now = getDraft();
    // What is being written for another task stays; these words are offered beside it.
    if (now.prompt.trim() && now.prompt !== words) keepFailed({ text: words, pictures: [] });
    else setDraft({ machine: m.id, device, cwd: card.cwd, space: card.space, agent: launch.agent, prompt: words, about: undefined, resume: undefined });
    router.push('/new');
  }
  return (
    <Panel
      text={hostWords(launch.line)}
      tone={launch.state === 'failed' ? t.err : launchTrouble(card) ? t.wait : undefined}
      more={words ? tr('交给它的话：{text}', { text: words }) : undefined}
    >
      {launch.state !== 'starting' && <Btn primary label={tr('看终端')} onPress={onTerminal} />}
      {over && !!words && supports(m, 'open') && <Btn label={tr('用这些话重新开')} onPress={again} />}
    </Panel>
  );
}
