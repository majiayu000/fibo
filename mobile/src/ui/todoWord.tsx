// A todo's state in the computer's words, coloured: yours to judge, being worked on, quiet.
import { StyleSheet, Text } from 'react-native';
import { hostWords, tr } from '../i18n';
import type { Todo } from '../remote/hub';
import type { Theme } from './theme';
import { dueTone, todoTone } from './todos';

export function StateWord({ todo, t, lastSeen }: { todo: Todo; t: Theme; lastSeen: boolean }) {
  if (!todo.state_label && !lastSeen) return null;
  const state = todo.state_label ? hostWords(todo.state_label) : '';
  const word = lastSeen ? (state ? tr('上次：{state}', { state }) : tr('断开前')) : state;
  const tone = lastSeen ? 'dim' : todoTone(todo);
  const fg = tone === 'ok' ? t.ok : tone === 'run' ? t.run : t.dim;
  const bg = tone === 'ok' ? t.okBg : t.well;
  return <Text style={[s.state, { color: fg, backgroundColor: bg }]}>{word}</Text>;
}

/** When to look at it again, in the computer's words (`已到期 3 天`). */
export function DueWord({ todo, t }: { todo: Todo; t: Theme }) {
  if (!todo.due_label) return null;
  const tone = dueTone(todo);
  return <Text style={{ fontSize: 13, color: tone === 'dim' ? t.dim : t[tone], fontWeight: tone === 'dim' ? '400' : '600' }}>{todo.due_label}</Text>;
}

const s = StyleSheet.create({
  state: { fontSize: 12, borderRadius: 6, paddingHorizontal: 6, paddingVertical: 1, overflow: 'hidden', marginTop: 2 },
});
