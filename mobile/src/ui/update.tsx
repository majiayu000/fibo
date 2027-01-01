// An Agent asking whether to update itself, before anything else (Codex's 「Update
// available」). The machine presses the key while the menu is still there; here the person
// decides. Nothing updates on its own.
import { useState } from 'react';
import { Text, View } from 'react-native';
import { answerFirst, oops } from '../actions';
import type { Card } from '../remote/hub';
import { Btn, guardRowPress, mono } from './kit';
import { updateWords } from './parse';
import { agentName } from './status';
import { useTheme } from './theme';
import { useSettled } from './useHold';
import { tr } from '../i18n';

/** `place` is where the card sits in its list: moved, a tap waits as it does for a new card. */
export function UpdateAsk({ machine, device, card, can, place = '' }: { machine: string; device: string | undefined; card: Card; can: boolean; place?: string }) {
  const t = useTheme();
  const [busy, setBusy] = useState(false);
  const settled = useSettled(JSON.stringify([device, card.id, card.wait_instance, card.update?.question, place]));
  if (!card.update) return null;
  const words = updateWords(agentName(card));
  const answer = (update: boolean) => {
    if (busy || !settled.passes()) return;
    setBusy(true);
    answerFirst(machine, card, 'update', update, device)
      .catch((e) => oops((e as Error).message))
      .finally(() => setBusy(false));
  };
  return (
    <View style={{ gap: 10 }}>
      <Text style={{ color: t.text, fontSize: 14, lineHeight: 20 }}>{words.ask}</Text>
      <Text selectable numberOfLines={2} style={{ fontFamily: mono, fontSize: 13, color: t.text, backgroundColor: t.well, borderRadius: 10, padding: 10, overflow: 'hidden' }}>
        {card.update.question}
      </Text>
      <Text style={{ color: t.dim, fontSize: 13, lineHeight: 19 }}>{words.means}</Text>
      {can && device && card.wait_instance ? (
        <View style={{ flexDirection: 'row', gap: 8 }} {...guardRowPress(busy || !settled.ready)}>
          <Btn primary label={tr('跳过这次')} disabled={busy || !settled.ready} onPress={() => answer(false)} />
          <Btn label={tr('现在更新')} disabled={busy || !settled.ready} onPress={() => answer(true)} />
        </View>
      ) : (
        <Text style={{ color: t.dim, fontSize: 13 }}>{can ? tr('无法确认这条提示，请在电脑上处理') : tr('这台手机的权限不够，到电脑上回答。')}</Text>
      )}
    </View>
  );
}
