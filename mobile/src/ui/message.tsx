// A conversation's lines in the new look: your words in a grey bubble on the right, the
// Agent's flat across the width, and the work between them folded into one line.
import * as Clipboard from 'expo-clipboard';
import { memo, useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Image, Pressable, StyleSheet, Text, View } from 'react-native';
import { Icon } from './icons';
import { mono } from './kit';
import { Markdown } from './markdown';
import type { Tools } from '../remote/chatHistory';
import type { FileOpener } from './md/filelink';
import { readable } from './md/parse';
import { span } from './parse';
import { SelectSheet } from './sheets';
import { clock, useTheme } from './theme';
import { tk, tr } from '../i18n';

export type { Tools };
/** `stop`: not said by anyone, a turn that was stopped there; `text` is the computer's word for it. */
export type Message = { seq: number; at: number; role: 'user' | 'agent' | 'stop'; text: string; tools?: Tools | null };

const NOTE_MS = 3000;

/** What a long press leaves behind: a note in the meta line for a moment, and copying done. */
function useCopied() {
  const [note, setNote] = useState('');
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current);
    },
    [],
  );
  const say = useRef((text: string) => {
    setNote(text);
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => setNote(''), NOTE_MS);
  }).current;
  return [note, say] as const;
}

/** The meta line, with a way to pick out part of the text just after copying all of it. */
function Meta({ text, note, right, color, onSelect, whole }: { text: string; note: string; right?: boolean; color: string; onSelect: () => void; whole?: boolean }) {
  const t = useTheme();
  return (
    <Text numberOfLines={whole ? undefined : 1} style={[s.meta, { color }, right && { textAlign: 'right' }]}>
      {note === COPIED ? tr(COPIED) : note || text}
      {note === COPIED && (
        <Text style={{ color: t.link }} onPress={onSelect}>
          {` · ${tr('选择部分文字')}`}
        </Text>
      )}
    </Text>
  );
}

/** A `tk` key: said with `tr` where shown. */
const COPIED = tk('已复制全文');

export const Mine = memo(function Mine({ text, at, note, tone, copyable, onPress, pictures }: { text: string; at?: number; note?: string; tone?: 'pending' | 'queued' | 'error'; copyable?: boolean; onPress?: () => void; pictures?: string[] }) {
  const t = useTheme();
  const [said, say] = useCopied();
  const [selecting, setSelecting] = useState(false);
  // A picture-only message has thumbnails but no text to put on the clipboard.
  const canCopy = !!text && (!!copyable || !!onPress);
  return (
    <View style={{ gap: 6 }}>
      <Pressable
        disabled={!canCopy && !onPress}
        onPress={onPress}
        accessibilityRole={onPress ? 'button' : undefined}
        onLongPress={canCopy ? () => {
          Clipboard.setStringAsync(text).catch(() => undefined);
          say(COPIED);
        } : undefined}
        style={[s.mine, { backgroundColor: t.bubble }, tone === 'pending' && { opacity: 0.6 }, tone === 'queued' && { backgroundColor: t.waitBg, borderWidth: 1.5, borderStyle: 'dashed', borderColor: t.run }]}
      >
        {tone === 'queued' ? (
          // The return key says what a tap does: send it now, as Enter would.
          <View style={{ flexDirection: 'row', alignItems: 'flex-end', gap: 10 }}>
            <Text style={{ flexShrink: 1, color: t.text, fontSize: 15, lineHeight: 22 }}>{text}</Text>
            <View style={[s.enter, { backgroundColor: t.run }]}>
              <Icon name="enter" size={16} width={2.2} color={t.waitBg} />
            </View>
          </View>
        ) : (
          <>
            {!!pictures?.length && (
              <View style={s.pictures}>
                {pictures.map((uri, i) => (
                  <Image key={uri} source={{ uri }} style={[s.thumb, { backgroundColor: t.well }]} accessibilityLabel={tr('第 {n} 张图片', { n: i + 1 })} />
                ))}
              </View>
            )}
            {!!text && <Text style={{ color: t.text, fontSize: 15, lineHeight: 22 }}>{text}</Text>}
          </>
        )}
      </Pressable>
      {/* Why it failed and what to do about it, all of it: one line cut off the way out (11-16 walk). */}
      <Meta text={note ?? (at ? clock(at) : '')} note={said} right whole={tone === 'error'} color={tone === 'error' ? t.err : tone === 'queued' ? t.run : t.dim} onSelect={() => setSelecting(true)} />
      {selecting && <SelectSheet text={text} onClose={() => setSelecting(false)} />}
    </View>
  );
});

/** A stretch this long says so even with no command or edit to show: it read and thought. */
const LONG_S = 60;

/** 「干了 2 分钟 · 跑了 3 个命令 · 改了 chat.tsx +6 −2」, opening what it did call by call. */
/** `live`: the turn is still at it; the line turns and says this when it has nothing to count yet.
 *  `head`: said first, and enough for a line by itself. */
export const Worked = memo(function Worked({ tools, onPress, live, label, head }: { tools: Tools; onPress?: () => void; live?: string; label?: string; head?: string }) {
  const t = useTheme();
  const files = tools.files ?? [];
  const commands = tools.commands ?? 0;
  const took = tools.took ?? 0;
  // A stretch of reading has no command and no edit, but calls to look at all the same.
  const calls = !commands && !files.length ? (tools.calls ?? 0) : 0;
  if (live === undefined && !head && !commands && !files.length && !calls && took < LONG_S) return null;
  const added = files.reduce((n, f) => n + f.added, 0);
  const removed = files.reduce((n, f) => n + f.removed, 0);
  const counted = [head, took > 0 ? tr('干了 {time}', { time: span(took) }) : '', commands > 0 ? tr('跑了 {n} 个命令', { n: commands }) : '', calls > 0 ? tr('用了 {n} 个工具', { n: calls }) : ''].filter(Boolean).join(' · ');
  const name = files.length === 1 ? files[0].path.split('/').pop() : tr('{n} 个文件', { n: files.length });
  return (
    <Pressable onPress={onPress} disabled={!onPress} accessibilityRole={onPress ? 'button' : undefined} accessibilityLabel={label} style={[s.worked, { borderColor: t.sep }]}>
      {live !== undefined && <ActivityIndicator size="small" color={t.dim} />}
      <Text numberOfLines={1} style={{ color: t.dim, fontSize: 13, flex: 1 }}>
        {counted || (files.length ? '' : live)}
        {!!counted && files.length > 0 && ' · '}
        {files.length > 0 && `${tr('改了')} `}
        {files.length > 0 && (
          <Text style={{ fontFamily: mono, color: t.ok }}>
            {name} +{added} −{removed}
          </Text>
        )}
      </Text>
      {onPress && <Icon name="right" size={14} width={2} color={t.dim} />}
    </Pressable>
  );
});

export const Theirs = memo(function Theirs({ m, agent, onTools, files }: { m: Message; agent: string; onTools?: (seq: number) => void; files?: FileOpener }) {
  const t = useTheme();
  const [said, say] = useCopied();
  const [selecting, setSelecting] = useState(false);
  return (
    <View style={{ gap: 8 }}>
      {m.tools && <Worked tools={m.tools} onPress={onTools ? () => onTools(m.seq) : undefined} />}
      <Pressable
        onLongPress={() => {
          Clipboard.setStringAsync(readable(m.text)).catch(() => undefined);
          say(COPIED);
        }}
      >
        <Markdown text={m.text} t={t} color={t.text} onNote={say} files={files} />
      </Pressable>
      <Meta text={[clock(m.at), agent].filter(Boolean).join(' · ')} note={said} color={t.dim} onSelect={() => setSelecting(true)} />
      {selecting && <SelectSheet text={readable(m.text)} onClose={() => setSelecting(false)} />}
    </View>
  );
});

const s = StyleSheet.create({
  enter: { width: 28, height: 28, borderRadius: 14, alignItems: 'center', justifyContent: 'center' },
  mine: { alignSelf: 'flex-end', maxWidth: '80%', borderRadius: 20, paddingVertical: 11, paddingHorizontal: 15 },
  pictures: { flexDirection: 'row', flexWrap: 'wrap', gap: 6, marginBottom: 6 },
  thumb: { width: 96, height: 96, borderRadius: 12 },
  meta: { fontSize: 12 },
  worked: { flexDirection: 'row', alignItems: 'center', gap: 6, paddingVertical: 8, borderBottomWidth: 1 },
});
