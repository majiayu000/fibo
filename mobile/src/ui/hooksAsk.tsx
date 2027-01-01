// An Agent asking to have new or changed hooks reviewed, before anything else (Codex's
// 「Hooks need review」). What a hook runs can only be read on the computer, so from here the
// one answer is to start without them.
import { useState } from 'react';
import { Text, View } from 'react-native';
import { answerFirst, oops } from '../actions';
import type { Card } from '../remote/hub';
import { Btn, guardRowPress } from './kit';
import { hooksWords } from './parse';
import { agentName } from './status';
import { useTheme } from './theme';
import { useSettled } from './useHold';
import { tr } from '../i18n';

/** `place` is where the card sits in its list: moved, a tap waits as it does for a new card. */
export function HooksAsk({ machine, device, card, can, place = '' }: { machine: string; device: string | undefined; card: Card; can: boolean; place?: string }) {
  const t = useTheme();
  const [busy, setBusy] = useState(false);
  const settled = useSettled(JSON.stringify([device, card.id, card.wait_instance, card.hooks?.question, place]));
  if (!card.hooks) return null;
  const words = hooksWords(agentName(card), card.hooks.question);
  const skip = () => {
    if (busy || !settled.passes()) return;
    setBusy(true);
    answerFirst(machine, card, 'hooks', false, device)
      .catch((e) => oops((e as Error).message))
      .finally(() => setBusy(false));
  };
  return (
    <View style={{ gap: 10 }}>
      <Text style={{ color: t.text, fontSize: 14, lineHeight: 20 }}>{words.ask}</Text>
      <Text style={{ color: t.dim, fontSize: 13, lineHeight: 19 }}>{words.means}</Text>
      {can && device && card.wait_instance ? (
        <View style={{ flexDirection: 'row', gap: 8 }} {...guardRowPress(busy || !settled.ready)}>
          <Btn primary label={tr('先不用，继续')} disabled={busy || !settled.ready} onPress={skip} />
        </View>
      ) : (
        <Text style={{ color: t.dim, fontSize: 13 }}>{can ? tr('无法确认这条提示，请在电脑上处理') : tr('这台手机的权限不够，到电脑上回答。')}</Text>
      )}
    </View>
  );
}
