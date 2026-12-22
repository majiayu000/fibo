// 记一件待办: a title, your words if you want them kept, and the space it belongs to. It goes
// on the computer's list as if written there; no Agent starts until you say 接着做.
import { router, useFocusEffect } from 'expo-router';
import { useCallback, useEffect, useRef, useState } from 'react';
import { Pressable, ScrollView, StyleSheet, Text, TextInput, View } from 'react-native';
import { oops } from '@/actions';
import { tr } from '@/i18n';
import { getMachine, refresh, supports, useHub, write } from '@/remote/hub';
import { Label, Nav, Wide, noOutline } from '@/ui/kit';
import { KeyboardSafe, useBottomOverKeyboard } from '@/ui/keyboard';
import { useTheme } from '@/ui/theme';

export default function TodoNew() {
  const t = useTheme();
  const bottom = useBottomOverKeyboard();
  const { machines } = useHub();
  const able = machines.filter((m) => supports(m, 'todoadd'));
  const [target, setTarget] = useState<{ id: string; device: string }>();
  const previous = machines.find((x) => x.id === target?.id);
  const pairingChanged = previous && previous.link.device !== target?.device;
  const m = target ? (pairingChanged ? undefined : previous) : able[0];
  const writable = supports(m, 'todoadd');
  const choices = m && !writable ? [m, ...able] : able;
  const spaces = Object.entries(m?.spaces ?? {}).sort((a, b) => a[1].localeCompare(b[1]));
  const [space, setSpace] = useState('');
  const firstSpace = spaces[0]?.[0];
  useEffect(() => {
    if (!target && m) setTarget({ id: m.id, device: m.link.device });
    if (!space && firstSpace && writable) setSpace(firstSpace);
  }, [target, m, space, firstSpace, writable]);
  const chosen = spaces.some(([id]) => id === space) ? space : '';
  const [title, setTitle] = useState('');
  const [said, setSaid] = useState('');
  const [busy, setBusy] = useState(false);
  // Keyboard submit and Save can share a render before busy takes effect.
  const saving = useRef(false);
  const ready = writable && !!chosen && !!title.trim() && !busy;
  const visit = useRef<symbol | null>(null);
  useFocusEffect(useCallback(() => {
    visit.current = Symbol();
    return () => { visit.current = null; };
  }, []));

  function pickMachine(id: string, device: string) {
    if (busy || (id === target?.id && device === target.device)) return;
    setTarget({ id, device });
    setSpace('');
  }

  async function save() {
    const started = visit.current;
    if (!m || !ready || !started || saving.current) return;
    const device = m.link.device;
    const current = () => visit.current === started && getMachine(m.id)?.link.device === device;
    if (!current()) return;
    saving.current = true;
    setBusy(true);
    try {
      await write(m.id, 'todoadd', { title: title.trim(), said: said.trim(), space: chosen }, { device });
      await refresh(m.id);
      if (current()) router.back();
    } catch (e) {
      if (current()) oops((e as Error).message);
    } finally {
      saving.current = false;
      setBusy(false);
    }
  }

  const chip = (key: string, label: string, on: boolean, onPress: () => void) => (
    <Pressable
      key={key}
      disabled={busy}
      accessibilityRole="button"
      accessibilityState={{ selected: on }}
      onPress={onPress}
      style={[s.chip, { borderColor: on ? t.act : t.line, backgroundColor: on ? t.act : t.card }]}
    >
      <Text style={{ fontSize: 14, color: on ? t.onAct : t.text }}>{label}</Text>
    </Pressable>
  );

  return (
    <KeyboardSafe style={{ backgroundColor: t.bg }}>
      <Nav close big title={tr('记一件待办')} sub={tr('记在电脑的待办里，要做时点「接着做」')} />
      <ScrollView contentContainerStyle={{ paddingHorizontal: 18, paddingTop: 8, gap: 16, paddingBottom: 16 }} keyboardShouldPersistTaps="handled">
        {!writable && <Text style={{ fontSize: 14, color: t.dim }}>{pairingChanged
          ? tr('选中电脑的配对已更改，请重新选择。')
          : target
            ? tr('选中的电脑暂时不能记待办。等它恢复，或手动选另一台。')
            : tr('没有能记待办的电脑：电脑要在线、更新到新版本，这台手机要有完全控制权限。')}</Text>}
        {writable && space && !chosen && <Text style={{ fontSize: 14, color: t.dim }}>{tr('选中的空间已不可用，请重新选择。')}</Text>}
        <View style={s.field}>
          <Label>{tr('要做的事')}</Label>
          <TextInput
            value={title}
            editable={!busy}
            onChangeText={setTitle}
            placeholder={tr('一句话写清要做什么')}
            placeholderTextColor={t.dim}
            autoFocus
            returnKeyType="done"
            onSubmitEditing={save}
            style={[s.input, { color: t.text, borderColor: t.line, backgroundColor: t.card }, noOutline]}
          />
        </View>
        <View style={s.field}>
          <Label>{tr('你说的（可不填）')}</Label>
          <TextInput
            value={said}
            editable={!busy}
            onChangeText={setSaid}
            placeholder={tr('背景、要求，交给 Agent 时原样带上')}
            placeholderTextColor={t.dim}
            multiline
            style={[s.input, { minHeight: 96, textAlignVertical: 'top', color: t.text, borderColor: t.line, backgroundColor: t.card }, noOutline]}
          />
        </View>
        {choices.length > 0 && (
          <View style={s.field}>
            <Label>{tr('电脑')}</Label>
            <View style={s.chips}>{choices.map((x) => chip(x.id, x.name || tr('电脑'), x.id === m?.id, () => pickMachine(x.id, x.link.device)))}</View>
          </View>
        )}
        {spaces.length > 0 && (
          <View style={s.field}>
            <Label>{tr('空间')}</Label>
            <View style={s.chips}>{spaces.map(([id, name]) => chip(id, name, id === chosen, () => setSpace(id)))}</View>
          </View>
        )}
      </ScrollView>
      <View style={{ paddingHorizontal: 18, paddingTop: 8, paddingBottom: bottom + 12 }}>
        <Wide label={busy ? tr('正在记…') : tr('记下')} disabled={!ready} onPress={save} />
      </View>
    </KeyboardSafe>
  );
}

const s = StyleSheet.create({
  field: { gap: 8 },
  input: { borderWidth: 1, borderRadius: 14, paddingHorizontal: 14, paddingVertical: 12, fontSize: 16 },
  chips: { flexDirection: 'row', flexWrap: 'wrap', gap: 8 },
  chip: { height: 36, borderRadius: 18, borderWidth: 1, justifyContent: 'center', paddingHorizontal: 14 },
});
