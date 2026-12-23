// One stretch of an Agent's work, call by call: what the summary line in the conversation
// folds. Fetched when opened and kept only while this screen is; a tool's text is never
// saved on the phone.
import { router, useLocalSearchParams } from 'expo-router';
import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { ActivityIndicator, FlatList, Pressable, StyleSheet, Text, View } from 'react-native';
import { NOT_YET, remote, supports, useHub } from '@/remote/hub';
import { Icon, type IconName } from '@/ui/icons';
import { Nav, Notice, mono, useBottom } from '@/ui/kit';
import type { Tools as Summary } from '@/ui/message';
import { span } from '@/ui/parse';
import { useTheme } from '@/ui/theme';
import { metaWords, type ToolCall } from '@/ui/toolview';
import { tr } from '@/i18n';

/** Rows of one height: 2,007 of them scroll as lightly as twenty. */
const ROW = 62;

const ICONS: Record<string, IconName> = { command: 'prompt', edit: 'diff', read: 'file', search: 'search', web: 'globe', agent: 'computer' };

const Row = memo(function Row({ call, onOpen }: { call: ToolCall; onOpen: (id: string) => void }) {
  const t = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={tr('{what}，{meta}', { what: call.about || call.label || call.name, meta: metaWords(call) })}
      onPress={() => onOpen(call.id)}
      style={({ pressed }) => [s.row, { borderColor: t.sep }, pressed && { backgroundColor: t.well }]}
    >
      <Icon name={call.failed ? 'alert' : (ICONS[call.kind] ?? 'gear')} size={18} width={1.8} color={call.failed ? t.err : t.dim} />
      <View style={{ flex: 1, minWidth: 0, gap: 3 }}>
        <Text numberOfLines={call.about ? 2 : 1} ellipsizeMode={call.about ? 'tail' : 'middle'} style={[call.about ? s.about : s.label, { color: call.failed ? t.err : t.text }]}>
          {call.about || call.label || tr('（没有说明）')}
        </Text>
        <Text numberOfLines={1} style={{ fontSize: 12, color: call.failed ? t.err : t.dim }}>
          {metaWords(call)}
        </Text>
      </View>
      <Icon name="right" size={14} width={2} color={t.dim} />
    </Pressable>
  );
});

function summaryWords(tools: Summary | undefined, shown: number, more: boolean): string {
  if (!tools) return '';
  const calls = tools.calls ?? shown;
  return [tools.took ? tr('干了 {time}', { time: span(tools.took) }) : '', tr('{n} 次调用', { n: more ? calls || shown : shown }), tools.commands ? tr('{n} 个命令', { n: tools.commands }) : ''].filter(Boolean).join(' · ');
}

type Page = { tools?: Summary; calls: ToolCall[]; next?: number; gone?: boolean };

type ToolsRoute = { machine: string; terminal: string; session: string; seq?: string; stopped?: string };

export default function ToolsScreen() {
  // No `seq`: the turn still going, since the last thing it said; `stopped`: the turn stopped
  // before it answered, up to where it was stopped.
  const { machine, terminal, session, seq, stopped } = useLocalSearchParams<ToolsRoute>();
  return (
    <ToolCalls key={JSON.stringify([machine, terminal, session, seq, stopped])}
      machine={machine} terminal={terminal} session={session} seq={seq} stopped={stopped} />
  );
}

function ToolCalls({ machine, session, seq, stopped }: ToolsRoute) {
  const t = useTheme();
  const bottom = useBottom();
  const { machines } = useHub();
  const m = machines.find((x) => x.id === machine);
  const online = m?.status === 'online';
  const can = supports(m, 'toolcalls');
  const [calls, setCalls] = useState<ToolCall[]>([]);
  const [tools, setTools] = useState<Summary>();
  const [gone, setGone] = useState(false);
  const [error, setError] = useState('');
  const [loading, setLoading] = useState(true);
  const next = useRef<number | undefined>(undefined);
  const busy = useRef(false);
  const mounted = useRef(false);
  useLayoutEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);


  const page = useCallback(
    async (after?: number) => {
      const r = remote(machine);
      if (!r || !mounted.current || busy.current) return;
      busy.current = true;
      try {
        const ask: Record<string, unknown> = seq ? { session, seq: Number(seq) } : stopped ? { session, stopped: true } : { session };
        if (after !== undefined) ask.after = after;
        const p = await r.request<Page>('toolcalls', ask);
        if (!mounted.current) return;
        next.current = p.next;
        if (after === undefined) {
          setTools(p.tools);
          setCalls(p.calls);
        } else setCalls((have) => [...have, ...p.calls]);
        setGone(!!p.gone);
        setError('');
        // A page can be all scripts its commands stand in for: go on until something shows.
        busy.current = false;
        if (p.next !== undefined && p.calls.length === 0) await page(p.next);
      } catch (e) {
        if (mounted.current) setError((e as Error).message);
      } finally {
        busy.current = false;
        if (mounted.current) setLoading(false);
      }
    },
    [machine, session, seq, stopped],
  );

  useEffect(() => {
    if (online && can) page();
    else setLoading(false);
  }, [online, can, page]);

  const open = useCallback(
    (id: string) => router.push({ pathname: '/tool', params: { machine, session, call: id } }),
    [machine, session],
  );
  const renderItem = useCallback(({ item }: { item: ToolCall }) => <Row call={item} onOpen={open} />, [open]);
  const files = tools?.files ?? [];
  // The computer reads a turn's changes by the terminal its conversation runs in, now.
  const pane = m?.cards.find((c) => c.session === session)?.id;

  return (
    <View style={{ flex: 1, backgroundColor: t.bg }}>
      <Nav rule title={seq || stopped ? tr('这段做了什么') : tr('它到现在做了什么')} sub={summaryWords(tools, calls.length, next.current !== undefined)} />
      {files.length > 0 && (
        <Pressable
          disabled={!pane}
          accessibilityRole={pane ? 'button' : 'text'}
          accessibilityLabel={pane ? tr('看改动') : undefined}
          onPress={() => pane && router.push({ pathname: '/diff', params: { machine, terminal: pane, turn: '1', session, ...(calls[0]?.at ? { at: String(calls[0].at) } : {}) } })}
          style={({ pressed }) => [s.files, { borderColor: t.sep }, pressed && { backgroundColor: t.well }]}
        >
          <Icon name="diff" size={18} width={1.8} color={t.ok} />
          <Text numberOfLines={1} style={{ flex: 1, fontSize: 14, color: t.text }}>
            {tr('改了')}{' '}
            <Text style={{ fontFamily: mono, fontSize: 13, color: t.ok }}>
              {files.length === 1 ? files[0].path.split('/').pop() : tr('{n} 个文件', { n: files.length })} +{files.reduce((n, f) => n + f.added, 0)} −{files.reduce((n, f) => n + f.removed, 0)}
            </Text>
          </Text>
          {!!pane && <Text style={{ fontSize: 13, color: t.dim }}>{tr('看改动')}</Text>}
          {!!pane && <Icon name="right" size={14} width={2} color={t.dim} />}
        </Pressable>
      )}
      {gone && <Notice text={tr('原始记录已不在：只剩下这份清单，看不到每条的内容')} />}
      {!online ? (
        <Notice text={m?.error ?? tr('电脑没连上')} />
      ) : !can ? (
        <Notice text={tr(NOT_YET)} />
      ) : error ? (
        <Notice text={error} />
      ) : loading ? (
        <ActivityIndicator style={{ marginTop: 40 }} />
      ) : (
        <FlatList
          data={calls}
          keyExtractor={(c) => c.id}
          renderItem={renderItem}
          getItemLayout={(_, i) => ({ length: ROW, offset: ROW * i, index: i })}
          initialNumToRender={14}
          maxToRenderPerBatch={14}
          windowSize={7}
          onEndReached={() => next.current !== undefined && page(next.current)}
          onEndReachedThreshold={1.5}
          contentContainerStyle={{ paddingBottom: bottom + 16 }}
          ListEmptyComponent={<Notice text={tr('这一段没有工具调用')} />}
        />
      )}
    </View>
  );
}

const s = StyleSheet.create({
  row: { height: ROW, flexDirection: 'row', alignItems: 'center', gap: 12, paddingHorizontal: 18, borderBottomWidth: 1 },
  label: { fontFamily: mono, fontSize: 13 },
  about: { fontSize: 14, lineHeight: 20 },
  files: { flexDirection: 'row', alignItems: 'center', gap: 12, paddingHorizontal: 18, height: 50, borderBottomWidth: 1 },
});
