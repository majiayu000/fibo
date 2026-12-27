// What a conversation with no running terminal says of itself. Apart from the panel so tests
// read it without React Native.
import { hostWords, tr } from '../i18n';
import type { Machine } from '../remote/types';
import type { Target } from './chatTarget';

/** `can`: 接着聊 is offered beside these words. */
export function closedWords({ terminal, session, other, pane, taken }: Target, m: Machine, can: boolean): string {
  // The page can outlive the recent list, or have followed this conversation to another pane.
  const tried = session && pane?.id === terminal && pane.launch?.session === session ? pane.launch : undefined;
  const said = tried ? hostWords(tried.line) : other?.detail ? hostWords(other.detail) : '';
  if (other?.kind === 'background') {
    const line = can
      ? tr('它在电脑后台里跑，没有终端；接着聊会把它接到一个终端里')
      : tr('它在电脑后台里跑，没有终端，手机上只能看');
    return said ? `${line}\n${hostWords(other.status_label)} · ${said}` : line;
  }
  if (other?.kind === 'external') return tr('它在电脑上别的终端程序里运行，手机上只能看');
  if (said) return said;
  if (taken) return tr('这个终端里换成了另一段对话');
  if (pane) return tr('这段对话已经不在这个终端里了');
  // A space put aside takes its terminals off the list too, and nothing says which.
  if (m.quietSpaces?.length) return tr('电脑没有列出它：终端关了，或者它的空间先不管了');
  return terminal ? tr('这个终端已经关了') : tr('这段对话没有在运行的终端');
}
