// 额度恢复后接着做 above the composer: the box and its line exactly as the computer gives them on
// the card. The computer checks the conversation and turn again, and types 继续 when it is time.
import { useState } from 'react';
import { Text, View } from 'react-native';
import { oops } from '../actions';
import { type Card, refresh, write } from '../remote/hub';
import { Switch } from './kit';
import { useTheme } from './theme';
import { tr } from '../i18n';

export function ContinueRow({ machine, device, card, can }: { machine: string; device?: string; card: Card; can: boolean }) {
  const t = useTheme();
  const [busy, setBusy] = useState(false);
  const { session, turn, continue_after: shown } = card;
  if (!shown) return null;
  async function set(on: boolean) {
    setBusy(true);
    try {
      await write(machine, 'continueafter', { session, turn, on }, { device, capability: 'continueafter' });
    } catch (e) {
      oops((e as Error).message);
    } finally {
      // Refused or unsure, what the computer has now is what to show.
      await refresh(machine);
      setBusy(false);
    }
  }
  const box = can && !!session && !!turn && typeof shown.ticked === 'boolean';
  return (
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: 12, paddingHorizontal: 18, paddingVertical: 8 }}>
      <View style={{ flex: 1, gap: 2 }}>
        {box && <Text style={{ color: t.text, fontSize: 15 }}>{tr('额度恢复后接着做')}</Text>}
        {!!shown.line && <Text style={{ color: t.dim, fontSize: 13, lineHeight: 18 }}>{shown.line}</Text>}
      </View>
      {box && <Switch on={!!shown.ticked} onChange={(on) => void set(on)} label={tr('额度恢复后接着做')} disabled={busy} />}
    </View>
  );
}
