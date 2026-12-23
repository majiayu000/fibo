import { useRef, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { canMarkDone, canSettle, oops, settle } from '../actions';
import { tr } from '../i18n';
import type { Card, Machine } from '../remote/hub';
import type { OutcomeUndo } from '../remote/outcome';
import { Icon } from './icons';
import { useTheme } from './theme';

export function CompletionButton({ onPress, title, undo }: { onPress: () => Promise<void>; title?: string; undo?: boolean }) {
  const t = useTheme();
  const [busy, setBusy] = useState(false);
  const sending = useRef(false);
  const label = undo ? tr('撤销') : tr('标记完成');
  async function press() {
    if (sending.current) return;
    sending.current = true;
    setBusy(true);
    try {
      await onPress();
    } catch (e) {
      oops((e as Error).message);
    } finally {
      sending.current = false;
      setBusy(false);
    }
  }
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={title ? `${label} · ${title}` : label}
      accessibilityState={{ disabled: busy, busy }}
      disabled={busy}
      onPress={press}
      style={({ pressed }) => ({
        flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: 5,
        borderRadius: 22, minHeight: 44, paddingHorizontal: 14,
        backgroundColor: undo ? t.well : t.okBg, opacity: busy ? 0.5 : pressed ? 0.7 : 1,
      })}
    >
      {!undo && <Icon name="check" size={17} width={2} color={t.ok} />}
      <Text style={{ fontSize: 14, fontWeight: '600', color: undo ? t.text : t.ok }}>{label}</Text>
    </Pressable>
  );
}

/** The chat is keyed by pairing and session, this row by turn. A newer decision ends Undo. */
export function ChatCompletion({ m, c }: { m: Machine; c: Card }) {
  const t = useTheme();
  const [receipt, setReceipt] = useState<OutcomeUndo | null>(null);
  const undo = receipt && c.outcome_seen === 'Completed' && c.outcome_version === receipt.version ? receipt : null;
  if (undo) {
    if (!canSettle(m, c) || c.phase !== 'idle' || c.approval) return null;
  } else if (!canMarkDone(m, c)) return null;
  return (
    <View style={{ marginHorizontal: 12, marginBottom: 8 }}>
      {undo ? (
        <View style={{ flexDirection: 'row', alignItems: 'center', gap: 8, paddingLeft: 6 }}>
          <Icon name="check" size={18} width={2} color={t.ok} />
          <Text accessibilityLiveRegion="polite" style={{ flex: 1, fontSize: 15, color: t.ok }}>{tr('已标记完成')}</Text>
          <CompletionButton undo onPress={async () => {
            await settle(m, c, undo.before);
            setReceipt(null);
          }} />
        </View>
      ) : (
        <CompletionButton onPress={async () => setReceipt(await settle(m, c, 'Completed'))} />
      )}
    </View>
  );
}
