// A file a chat names, read from the computer the conversation runs on (its `file` op: only a
// fully controlling phone, only in the conversation's repository): Markdown drawn, text and
// source as written (a web page too), a picture to look at.
// Read only. When it cannot be read, it says why; the path can always be copied.
import * as Clipboard from 'expo-clipboard';
import { useLocalSearchParams } from 'expo-router';
import { useEffect, useMemo, useState } from 'react';
import { ActivityIndicator, ScrollView, Text, View } from 'react-native';
import type { FileRead } from '@/remote/changes';
import { NOT_YET, remote, supports, useHub } from '@/remote/hub';
import { CodeView } from '@/ui/codeview';
import { Btn, Nav, Notice, mono, useBottom } from '@/ui/kit';
import { Markdown } from '@/ui/markdown';
import { previewLocation } from '@/ui/md/filelink';
import { PictureView } from '@/ui/picture';
import { useTheme } from '@/ui/theme';
import { textRows } from '@/ui/toolview';
import { useFiles } from '@/ui/useFiles';
import { tr } from '@/i18n';

const noGap = () => <View />;

export default function FileScreen() {
  const { machine, terminal, path } = useLocalSearchParams<{ machine: string; terminal: string; path: string }>();
  return <FileDetail key={JSON.stringify([machine, terminal, path])} machine={machine} terminal={terminal} path={path} />;
}

function FileDetail({ machine, terminal, path }: { machine: string; terminal: string; path: string }) {
  const t = useTheme();
  const bottom = useBottom();
  const { machines } = useHub();
  const m = machines.find((x) => x.id === machine);
  const online = m?.status === 'online';
  const can = supports(m, 'file');
  const [read, setRead] = useState<FileRead | null>(null);
  const [error, setError] = useState('');
  const [copied, setCopied] = useState('');

  useEffect(() => {
    const r = online && can ? remote(machine) : null;
    if (!r) return;
    let live = true;
    r.request<FileRead>('file', { terminal, path })
      .then((f) => live && (setRead(f), setError('')))
      .catch((e) => live && setError((e as Error).message));
    return () => {
      live = false;
    };
  }, [online, can, machine, terminal, path]);

  // A lesser pairing is told so; an older computer lists no `file` for any phone.
  const why = !online
    ? (m?.error ?? tr('电脑没连上'))
    : !can
      ? m?.role && m.role !== 'full'
        ? tr('这台手机的配对权限不能读电脑上的文件')
        : tr(NOT_YET)
      : error;
  const full = read?.path ?? path;
  const copy = () => {
    Clipboard.setStringAsync(full).catch(() => undefined);
    setCopied(tr('已复制路径 {path}', { path: full }));
  };
  const { name, near } = useMemo(() => previewLocation(full), [full]);
  const files = useFiles(m, terminal, near);
  // Prose wraps; source keeps its lines, and only the rows on screen are drawn.
  const prose = !!read && (read.markdown || /\.txt$/i.test(full));
  const rows = useMemo(() => (read && !prose && !read.image ? textRows(read.text) : []), [read, prose]);

  return (
    <View style={{ flex: 1, backgroundColor: t.bg }}>
      <Nav big title={name} sub={full} />
      {why ? (
        <Notice text={why} />
      ) : !read ? (
        <ActivityIndicator style={{ marginTop: 40 }} />
      ) : read.image ? (
        <>
          {read.shrunk && <Notice text={tr('图片太大，这是缩小后的样子')} />}
          <PictureView uri={`data:${read.mime ?? 'image/png'};base64,${read.image}`} name={name} />
        </>
      ) : !prose ? (
        <>
          <CodeView rows={rows} gap={noGap} />
          {read.truncated && <Notice text={tr('…太长，只显示了前面一部分')} />}
        </>
      ) : (
        <ScrollView contentContainerStyle={{ paddingHorizontal: 18, paddingTop: 4, paddingBottom: 16, gap: 10 }}>
          {read.markdown ? (
            <Markdown text={read.text} t={t} color={t.text} fold={false} onNote={setCopied} files={files} />
          ) : (
            <Text selectable style={{ fontFamily: mono, fontSize: 13, lineHeight: 20, color: t.text }}>
              {read.text}
            </Text>
          )}
          {read.truncated && <Notice text={tr('…太长，只显示了前面一部分')} />}
        </ScrollView>
      )}
      <View style={{ paddingHorizontal: 12, paddingTop: 8, paddingBottom: bottom + 8, gap: 6 }}>
        {copied !== '' && <Text style={{ fontSize: 12, color: t.dim }}>{copied}</Text>}
        <Btn label={tr('复制电脑路径')} onPress={copy} style={{ minHeight: 44, justifyContent: 'center' }} />
      </View>
    </View>
  );
}
