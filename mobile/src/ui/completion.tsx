import { useRef, useState } from 'react';
import { Pressable, Text } from 'react-native';
import { canMarkDone, canSettle, oops, settle } from '../actions';
import { tr } from '../i18n';
import type { Card, Machine } from '../remote/hub';
import type { OutcomeUndo } from '../remote/outcome';
import { Icon } from './icons';
import { useTheme } from './theme';

/** `small`: the capsule at the top right of a conversation, 36 pt drawn and 44 to the finger. */
export function CompletionButton({ onPress, title, undo, small }: { onPress: () => Promise<void>; title?: string; undo?: boolean; small?: boolean }) {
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
      hitSlop={small ? 4 : undefined}
      style={({ pressed }) => ({
        flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: small ? 4 : 5,
        borderRadius: 22, minHeight: small ? 36 : 44, paddingHorizontal: small ? 12 : 14,
        backgroundColor: undo ? t.well : t.okBg, opacity: busy ? 0.5 : pressed ? 0.7 : 1,
      })}
    >
      {!undo && <Icon name="check" size={small ? 16 : 17} width={2} color={t.ok} />}
      <Text style={{ fontSize: 14, fontWeight: '600', color: undo ? t.text : t.ok }}>{small && !undo ? tr('完成') : label}</Text>
    </Pressable>
  );
}

/** The top right of a conversation: 完成 while it may be called done, then 撤销 in its place.
 * The chat is keyed by pairing and session, this button by turn. A newer decision ends Undo. */
export function ChatCompletion({ m, c }: { m: Machine; c: Card }) {
  const [receipt, setReceipt] = useState<OutcomeUndo | null>(null);
  const undo = receipt && c.outcome_seen === 'Completed' && c.outcome_version === receipt.version ? receipt : null;
  if (undo) {
    if (!canSettle(m, c) || c.phase !== 'idle' || c.approval) return null;
    return (
      <CompletionButton small undo title={tr('已标记完成')} onPress={async () => {
        await settle(m, c, undo.before);
        setReceipt(null);
      }} />
    );
  }
  if (!canMarkDone(m, c)) return null;
  return <CompletionButton small onPress={async () => setReceipt(await settle(m, c, 'Completed'))} />;
}
