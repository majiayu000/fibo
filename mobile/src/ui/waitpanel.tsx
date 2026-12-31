// The strip above the composer while an Agent waits on you: what it asks and a way to answer
// it from here (see waits.ts for which way).
import { useEffect, useState } from 'react';
import { ScrollView, Text, View } from 'react-native';
import { Btn } from './kit';
import { useLate, useSettled } from './useHold';
import { useTheme } from './theme';
import { longWait, MENU_READ_MS, noKeysLine, type WaitView } from './waits';
import { tr } from '../i18n';

export function WaitPanel({
  view,
  canKey,
  reading = false,
  onKey,
  onTerminal,
}: {
  view: WaitView;
  /** The computer takes keys from this phone. */
  canKey: boolean;
  /** The computer knows it waits but has not read the menu off the screen yet. */
  reading?: boolean;
  onKey: (key: string) => void;
  onTerminal: () => void;
}) {
  const t = useTheme();
  const settled = useSettled(JSON.stringify([canKey, view.text, view.options]));
  const press = (key: string) => { if (settled.passes()) onKey(key); };
  // Six lines keep the composer in sight; a plan runs longer, and its steps were cut off with
  // only 「看终端」 to read them by (2026-11-26 walk). 看全文 opens it here, scrolling in place.
  const long = longWait(view.text);
  const [whole, setWhole] = useState(false);
  useEffect(() => setWhole(false), [view.text]);
  const late = useLate(reading ? view.text : null, MENU_READ_MS);
  return (
    <ScrollView
      style={{ flexGrow: 0, flexShrink: 1, minHeight: 0 }}
      contentContainerStyle={{ paddingHorizontal: 18, paddingBottom: 10, gap: 8 }}
      keyboardShouldPersistTaps="handled"
    >
      {view.plan && <Text style={{ color: t.wait, fontSize: 14, fontWeight: '500' }}>{tr('它要按这个计划开始')}</Text>}
      <Text numberOfLines={whole ? undefined : 6} style={{ color: t.wait, fontSize: 13, lineHeight: 19 }}>
        {view.text}
      </Text>
      {!!view.computer && <Text style={{ color: t.dim, fontSize: 13, lineHeight: 19 }}>{view.computer}</Text>}
      {!canKey && !view.computer && (
        <Text style={{ color: t.dim, fontSize: 13 }}>{noKeysLine(reading, late)}</Text>
      )}
      {canKey && (view.queued || view.question) && (
        <Text style={{ color: t.dim, fontSize: 13, lineHeight: 18 }}>
          {view.queued ? tr('回答请点「展开问题」。直接发消息可能会结束这次提问。')
            : view.options.length ? tr('点选一项，或在下方填写其他答案。') : tr('在下方输入答案，发送后提交给 Codex。')}
        </Text>
      )}
      {canKey && view.keys && (
        <Text style={{ color: t.dim, fontSize: 12, lineHeight: 17 }}>{tr('先点「看终端」看清楚，再用 ↑ ↓ 移到要的那项、按回车')}</Text>
      )}
      <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: 8 }}>
        {canKey && view.options.map((o) => (o.note
          // Its own line, so what the Agent wrote under it stays with it.
          ? (
            <View key={o.key} style={{ width: '100%', alignItems: 'flex-start', gap: 3 }}>
              <Btn label={o.label} disabled={!settled.ready} onPress={() => press(o.key)} />
              <Text style={{ color: t.dim, fontSize: 12, lineHeight: 17, paddingHorizontal: 4 }}>{o.note}</Text>
            </View>
          )
          : <Btn key={o.key} label={o.label} disabled={!settled.ready} onPress={() => press(o.key)} />))}
        {long && <Btn label={whole ? tr('收起') : tr('看全文')} onPress={() => setWhole(!whole)} />}
        <Btn label={tr('看终端')} onPress={onTerminal} />
        {canKey && view.keys && (
          <>
            <Btn label="↑" disabled={!settled.ready} onPress={() => press('up')} />
            <Btn label="↓" disabled={!settled.ready} onPress={() => press('down')} />
            <Btn label={tr('回车')} disabled={!settled.ready} onPress={() => press('enter')} />
          </>
        )}
        {canKey && view.question && <Btn label={tr('返回上一步')} disabled={!settled.ready} onPress={() => press('shift-right')} />}
        {canKey && !view.queued && !view.question && <Btn label="Esc" disabled={!settled.ready} onPress={() => press('esc')} />}
      </View>
      {canKey && !view.queued && !view.question && !!view.options.length && (
        <Text style={{ color: t.dim, fontSize: 12, lineHeight: 17 }}>
          {view.own ? tr('点选一项，或在下方填写其他答案。') : view.plan ? tr('要修改计划，请在电脑上输入') : tr('要填写其他答案，请在电脑上输入')}
        </Text>
      )}
    </ScrollView>
  );
}
