// What a composer's tag opens: what the computer read off the CLI, one row each. It says when it
// cannot: the Agent is busy, asking something, or a CLI it does not know. The model sheet also
// holds its effort, as the CLI's own /model does.
import { useEffect, useState } from 'react';
import { ActivityIndicator, Pressable, ScrollView, StyleSheet, Text, View } from 'react-native';
import { switchMode } from '../actions';
import { type ControlTarget, controlRemote } from '../remote/agentControl';
import { EffortRow } from './effortrow';
import { Frame } from './sheets';
import { currentMode, kindName, type ModeKind, type ModeOption, type ModeOptions } from './modes';
import { Icon } from './icons';
import { useTheme } from './theme';
import { tr } from '../i18n';

export function ModeSheet({
  machine,
  terminal,
  target,
  kind,
  effort,
  onClose,
  onError,
  onSync,
}: {
  machine: string;
  terminal: string;
  target: ControlTarget;
  kind: ModeKind;
  /** Show its effort under the models: the computer and the CLI can change it. */
  effort?: boolean;
  onClose: () => void;
  onError: (message: string) => void;
  /** Reports the authoritative current option read from the CLI (or chosen via `setmode`). */
  onSync?: (option: ModeOption) => void;
}) {
  const t = useTheme();
  const [got, setGot] = useState<ModeOptions | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState('');
  useEffect(() => {
    let live = true;
    const r = controlRemote(machine);
    if (!r) {
      setError(tr('电脑没连上'));
      return;
    }
    r.request<ModeOptions>('modes', { terminal, ...target, kind })
      .then((x) => {
        if (!live) return;
        setGot(x);
        const cur = currentMode(x);
        if (cur) onSync?.(cur);
      })
      .catch((e) => live && setError((e as Error).message));
    return () => {
      live = false;
    };
  }, [machine, terminal, target, kind, onSync]);
  async function pick(o: ModeOption) {
    if (busy || o.current) return;
    setBusy(o.key);
    try {
      if (await switchMode(machine, terminal, target, kind, o)) {
        onSync?.(o);
        onClose();
      }
    } catch (e) {
      // What it really is goes with the refusal; the tag keeps saying what the computer says.
      onError((e as Error).message);
    } finally {
      setBusy('');
    }
  }
  return (
    <Frame visible onClose={onClose}>
      <Text style={[s.title, { color: t.text }]}>{tr('换{kind}', { kind: kindName(kind) })}</Text>
      {!!error && <Text style={{ color: t.err, fontSize: 14, lineHeight: 20 }}>{error}</Text>}
      {!got && !error && <ActivityIndicator accessibilityLabel={tr('正在读')} color={t.dim} />}
      <ScrollView style={{ maxHeight: 420 }} keyboardShouldPersistTaps="handled">
        {got?.options.map((o) => (
          <Pressable
            key={o.key}
            accessibilityRole="button"
            accessibilityState={{ selected: !!o.current, busy: busy === o.key, disabled: !!o.current }}
            accessibilityLabel={o.current ? tr('{label}，正在用', { label: o.label }) : o.label}
            disabled={!!o.current || !!busy}
            onPress={() => pick(o)}
            style={({ pressed }) => [
              s.row,
              { borderColor: t.sep },
              o.current && o.full && { backgroundColor: t.errBg },
              pressed && { backgroundColor: t.well },
              !!busy && busy !== o.key && { opacity: 0.5 },
            ]}
          >
            <View style={{ flex: 1, gap: 2 }}>
              <Text style={{ color: o.full ? t.err : t.text, fontSize: 15 }}>{o.label}</Text>
              {!!o.detail && (
                <Text numberOfLines={kind === 'permission' ? undefined : 2} style={{ color: t.dim, fontSize: 13, lineHeight: 18 }}>
                  {o.detail}
                </Text>
              )}
            </View>
            {busy === o.key ? <ActivityIndicator color={t.dim} /> : o.current ? <Icon name="check" size={16} width={2.2} color={t.text} /> : null}
          </Pressable>
        ))}
      </ScrollView>
      {effort && <EffortRow machine={machine} terminal={terminal} target={target} start={!!got || !!error} onError={onError} />}
      {!!got?.note && <Text style={{ color: t.dim, fontSize: 13, lineHeight: 18 }}>{got.note}</Text>}
    </Frame>
  );
}

const s = StyleSheet.create({
  title: { fontSize: 17, fontWeight: '600', marginBottom: 8 },
  row: { flexDirection: 'row', alignItems: 'center', gap: 10, paddingVertical: 12, paddingHorizontal: 8, borderBottomWidth: 1, borderRadius: 10 },
});
