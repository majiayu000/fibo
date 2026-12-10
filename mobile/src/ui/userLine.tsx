// Memoized user bubble row that resolves local sent pictures with a stable array reference,
// so unrelated updates to `sentPictures` or the chat screen do not pierce `Mine`'s memo.
import { memo, useMemo } from 'react';
import { type Message, Mine } from './message';
import { type SentPictures, picturesFor, shownWords, wordsBeside } from './sent';

export const UserLine = memo(function UserLine({
  m,
  sentPictures,
  machine,
  terminal,
  session,
}: {
  m: Message;
  sentPictures: SentPictures[];
  machine: string;
  terminal: string;
  session: string | null;
}) {
  const files = useMemo(
    () => picturesFor(sentPictures, machine, terminal, session, m.text, m.at),
    [sentPictures, machine, terminal, session, m.text, m.at],
  );
  return files ? (
    <Mine text={wordsBeside(m.text)} pictures={files} at={m.at} copyable />
  ) : (
    <Mine text={shownWords(m.text)} at={m.at} copyable />
  );
});
