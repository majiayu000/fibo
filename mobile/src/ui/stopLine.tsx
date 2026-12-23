// Where a turn was stopped: one line in the conversation, in the computer's word, with when and
// what it had done since it last spoke. Those calls lead to no message, so nothing else opens them.
import { memo } from 'react';
import type { Message } from './message';
import { Worked } from './message';
import { clock } from './theme';
import { hostWords } from '../i18n';

export const StopLine = memo(function StopLine({ m, onTools }: { m: Message; onTools?: (seq: number) => void }) {
  const tools = m.tools ?? {};
  return (
    <Worked
      tools={tools}
      head={[hostWords(m.text), m.at ? clock(m.at) : ''].filter(Boolean).join(' ')}
      onPress={onTools && tools.calls ? () => onTools(m.seq) : undefined}
    />
  );
});
