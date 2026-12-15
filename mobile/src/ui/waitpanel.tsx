// The strip above the composer while an Agent waits on you: what it asks and a way to answer
// it from here (see waits.ts for which way).
import { useEffect, useState } from 'react';
import { ScrollView, Text, View } from 'react-native';
import { Btn } from './kit';
import { useTheme } from './theme';
import { longWait, type WaitView } from './waits';
import { tr } from '../i18n';

export function WaitPanel({
  view,
  canKey,
  onKeys,
  onTerminal,
}: {
  view: WaitView;
  /** The computer takes keys from this phone. */
  canKey: boolean;
  onKeys: (keys: string[]) => void;
  onTerminal: () => void;
}) {
  const t = useTheme();
  // Six lines keep the composer in sight; a plan runs longer, and its steps were cut off with
  // only 「看终端」 to read them by (2026-11-26 walk). 看全文 opens it here, scrolling in place.
  const long = longWait(view.text);
  const [whole, setWhole] = useState(false);
  useEffect(() => setWhole(false), [view.text]);
  return (
    <View style={{ paddingHorizontal: 18, paddingBottom: 10, gap: 8 }}>
      {view.plan && <Text style={{ color: t.wait, fontSize: 14, fontWeight: '500' }}>{tr('它要按这个计划开始')}</Text>}
      <ScrollView style={{ maxHeight: whole ? 300 : undefined }} scrollEnabled={whole} nestedScrollEnabled>
        <Text numberOfLines={whole ? undefined : 6} style={{ color: t.wait, fontSize: 13, lineHeight: 19 }}>
          {view.text}
        </Text>
      </ScrollView>
      {!!view.computer && <Text style={{ color: t.dim, fontSize: 13, lineHeight: 19 }}>{view.computer}</Text>}
      {!view.options.length && !view.computer && (
        <Text style={{ color: t.dim, fontSize: 12, lineHeight: 17 }}>{tr('先点「看终端」看清楚，再用 ↑ ↓ 移到要的那项、按回车')}</Text>
      )}
      <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: 8 }}>
        {canKey && view.options.map((o) => <Btn key={o.key} label={o.label} onPress={() => onKeys([o.key])} />)}
        {long && <Btn label={whole ? tr('收起') : tr('看全文')} onPress={() => setWhole(!whole)} />}
        <Btn label={tr('看终端')} onPress={onTerminal} />
        {canKey && view.keys && (
          <>
            <Btn label="↑" onPress={() => onKeys(['up'])} />
            <Btn label="↓" onPress={() => onKeys(['down'])} />
            <Btn label={tr('回车')} onPress={() => onKeys(['enter'])} />
          </>
        )}
        {canKey && <Btn label="Esc" onPress={() => onKeys(['esc'])} />}
      </View>
      {canKey && !!view.options.length && (
        <Text style={{ color: t.dim, fontSize: 12, lineHeight: 17 }}>
          {view.plan ? tr('要修改计划，请在电脑上输入') : tr('要填写其他答案，请在电脑上输入')}
        </Text>
      )}
    </View>
  );
}
