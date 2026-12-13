// Today's tokens on one computer, from its Agents' own logs (`usage`). No money: the
// computer has no price it could vouch for. The first read of a big log takes the computer
// a few asks; numbers grow until it says it is done.
import { useEffect, useState } from 'react';
import { StyleSheet, Text, View } from 'react-native';
import { tr } from '../i18n';
import { type Machine, remote, supports } from '../remote/hub';
import { Wide } from './kit';
import { compact } from './parse';
import { agentName } from './status';
import { useTheme } from './theme';

type Reading = { agents: { agent: string; agent_name?: string; tokens: number; cached: number }[]; partial: boolean };
type Tile = { source: ReturnType<typeof remote> } & ({ reading: Reading; since: number } | { retry: () => void; pending: boolean });

const AGAIN_MS = 1500;
const EVERY_MS = 60_000;

/** The phone's own midnight: 今天 is the day of whoever is holding it. */
const midnight = () => Math.floor(new Date().setHours(0, 0, 0, 0) / 1000);

export function TodayTokens({ m }: { m: Machine }) {
  const t = useTheme();
  const source = supports(m, 'usage') ? remote(m.id) : null;
  const [tile, setTile] = useState<Tile | null>(null);

  useEffect(() => {
    if (!source) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    const current = () => live && remote(m.id) === source;
    const load = async () => {
      if (!current()) return;
      const since = midnight();
      const reading = await source.request<Reading>('usage', { since }).catch(() => null);
      if (!current()) return;
      if (!reading) {
        // A refused read need not close the link. Pause here until one explicit retry.
        let retried = false;
        const retry = (): void => {
          if (retried || !current()) return;
          retried = true;
          setTile({ source, retry, pending: true });
          void load();
        };
        setTile({ source, retry, pending: false });
        return;
      }
      setTile({ source, reading, since });
      timer = setTimeout(load, reading.partial ? AGAIN_MS : EVERY_MS);
    };
    void load();
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [m.id, source]);

  if (!tile || tile.source !== source) return null;
  if ('retry' in tile) {
    const label = tile.pending ? tr('正在读取今天的 token 用量…') : tr('未能读取今天的 token 用量，点此重试');
    return <Wide label={label} kind="outline" wrap disabled={tile.pending} onPress={tile.retry} />;
  }
  if (tile.since !== midnight()) return null;
  const got = tile.reading;
  const tokens = got.agents.reduce((n, a) => n + a.tokens, 0);
  const cached = got.agents.reduce((n, a) => n + a.cached, 0);
  return (
    <View style={[s.card, { backgroundColor: t.card, borderColor: t.line }]}>
      <View style={s.row}>
        <Text style={{ fontSize: 12, color: t.dim }}>{tr('今天 tokens')}</Text>
        {got.partial && <Text style={{ fontSize: 12, color: t.dim }}>{tr('还在读日志…')}</Text>}
      </View>
      {(!got.partial || got.agents.length > 0) && (
        <>
          <Text style={{ fontSize: 22, fontWeight: '700', color: t.text }}>{compact(tokens)}</Text>
          <Text numberOfLines={2} style={{ fontSize: 12, lineHeight: 17, color: t.dim }}>
            {[...got.agents.map((a) => `${agentName(a)} ${compact(a.tokens)}`), cached ? tr('另有缓存读取 {n}', { n: compact(cached) }) : ''].filter(Boolean).join(' · ') || tr('今天还没有用量')}
          </Text>
        </>
      )}
    </View>
  );
}

const s = StyleSheet.create({
  card: { borderWidth: 1, borderRadius: 16, padding: 14, gap: 4 },
  row: { flexDirection: 'row', justifyContent: 'space-between' },
});
