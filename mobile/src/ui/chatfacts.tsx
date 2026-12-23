// `chatFacts` drawn under the last message (the list is inverted, so as its header).
import { useEffect, useState } from 'react';
import { Pressable, StyleSheet, Text, View } from 'react-native';
import { tr } from '../i18n';
import { createCopyNotice } from './copy';
import { type ChatFacts, ranFor } from './facts';
import { mono } from './kit';
import { useNow } from './now';
import { type Theme, useTheme } from './theme';
import { took } from './toolview';

/** Lines of an error shown before it is opened: a stack or a web page is mostly noise. */
const LINES = 8;
/** Subagents listed; a workflow can hold hundreds, and the line above counts them all. */
const SHOWN = 30;

function Failure({ text, t }: { text: string; t: Theme }) {
  const [open, setOpen] = useState(false);
  const [note, setNote] = useState('');
  const [copyNotice] = useState(() => createCopyNotice(setNote));
  useEffect(() => copyNotice.cancel, [copyNotice]);
  const long = text.length > 400 || text.split('\n').length > LINES;
  return (
    <View style={[s.error, { borderColor: t.err, backgroundColor: t.card }]}>
      <Text selectable numberOfLines={long && !open ? LINES : undefined} style={{ fontFamily: mono, fontSize: 13, lineHeight: 19, color: t.text }}>
        {text}
      </Text>
      <View style={s.acts}>
        {long && (
          <Pressable accessibilityRole="button" onPress={() => setOpen(!open)} style={s.act}>
            <Text style={{ fontSize: 14, color: t.dim }}>{open ? tr('收起') : tr('看全文')}</Text>
          </Pressable>
        )}
        <Pressable accessibilityRole="button" accessibilityLabel={tr('复制错误')} onPress={() => void copyNotice.copy(text, tr('已复制'))} style={s.act}>
          <Text style={{ fontSize: 14, color: t.dim }}>{note || tr('复制错误')}</Text>
        </Pressable>
      </View>
    </View>
  );
}

function Subagents({ line, live, list, t }: NonNullable<ChatFacts['subagents']> & { t: Theme }) {
  const [open, setOpen] = useState(false);
  const now = useNow();
  return (
    <View>
      <Pressable accessibilityRole="button" accessibilityState={{ expanded: open }} onPress={() => setOpen(!open)} style={s.fold}>
        <Text numberOfLines={1} style={{ flex: 1, fontSize: 13, color: t.dim }}>{line}</Text>
        <Text style={{ fontSize: 13, color: t.dim }}>{open ? tr('收起') : tr('看有哪些')}</Text>
      </Pressable>
      {open && list.slice(0, SHOWN).map((a) => {
        const on = live && a.ended == null;
        const time = took(ranFor(a, live, now));
        return (
          <View key={a.id} style={s.sub}>
            <Text style={{ width: 14, textAlign: 'center', fontSize: 12, color: on ? t.run : a.stopped ? t.err : t.ok }}>
              {on ? '·' : a.stopped ? '✗' : '✓'}
            </Text>
            <Text numberOfLines={1} style={{ flex: 1, fontSize: 13, color: t.text }}>{a.name}</Text>
            <Text style={{ fontSize: 12, color: t.dim }}>
              {[on ? tr('还没结束') : a.stopped ? tr('中断') : '', time].filter(Boolean).join(' · ')}
            </Text>
          </View>
        );
      })}
      {open && list.length > SHOWN && (
        <Text style={{ fontSize: 12, color: t.dim, paddingLeft: 22 }}>{tr('还有 {n} 个没列出', { n: list.length - SHOWN })}</Text>
      )}
    </View>
  );
}

export function ChatFactsView({ facts }: { facts: ChatFacts }) {
  const t = useTheme();
  return (
    <View style={{ gap: 6 }}>
      {!!facts.error && <Failure text={facts.error} t={t} />}
      {!!facts.line && <Text style={{ fontSize: 13, lineHeight: 19, color: t.dim }}>{facts.line}</Text>}
      {facts.subagents && <Subagents {...facts.subagents} t={t} />}
    </View>
  );
}

const s = StyleSheet.create({
  error: { borderWidth: 1, borderRadius: 14, paddingHorizontal: 12, paddingTop: 10, gap: 2 },
  acts: { flexDirection: 'row', justifyContent: 'flex-end', gap: 8 },
  act: { minHeight: 44, minWidth: 64, alignItems: 'center', justifyContent: 'center', paddingHorizontal: 8 },
  fold: { flexDirection: 'row', alignItems: 'center', gap: 10, minHeight: 44 },
  sub: { flexDirection: 'row', alignItems: 'center', gap: 8, minHeight: 26 },
});
