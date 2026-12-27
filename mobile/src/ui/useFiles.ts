// Opening a file on the computer that a conversation names, from the chat and from a file already
// open (its links start in its own folder; a path in backticks is the repository's).
import { router } from 'expo-router';
import { useMemo } from 'react';
import { type Machine, supports } from '../remote/hub';
import type { FileOpener } from './md/filelink';

export function useFiles(m: Machine | undefined, terminal: string, session: string | null, near?: (path: string) => string): FileOpener {
  const machine = m?.id ?? '';
  const media = supports(m, 'filemedia');
  return useMemo(
    () => ({
      media,
      open: (path, written) => router.push({ pathname: '/file', params: { machine, terminal, session: session ?? '', path: near && written === 'link' ? near(path) : path } }),
    }),
    [machine, terminal, session, media, near],
  );
}
