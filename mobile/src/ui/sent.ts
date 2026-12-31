// Whether a message the phone sent is now in the conversation's log, so its 「发送中」 copy can go.
import { tr } from '../i18n';
import type { Target } from './chatTarget';

/**
 * How a picture shows in the logged message: Claude Code and Codex `[Image #1]`, OpenCode
 * `[Image 1]`; a new task's pictures reach Claude Code as `@<runtime>/phone-images/<file>`.
 */
const PICTURE = /\[Image #?\d+\]|@\S*[\\/]phone-images[\\/]\S+/;

/**
 * The same words, wherever the pictures' tags landed: Claude Code logs the words first and the
 * tag after them (`what colors?[Image #1]`), however they were pasted.
 */
export function sameWords(logged: string, sent: string, pictures = 0) {
  const words = (s: string) => s.replace(new RegExp(PICTURE, 'g'), ' ').replace(/\s+/g, ' ').trim();
  return pictures
    ? words(logged) === words(sent) && logged.match(new RegExp(PICTURE, 'g'))?.length === pictures
    : logged.trim() === sent.trim();
}

/**
 * Your message as the bubble shows it: the pictures' tags, which only the CLI reads, become
 * 「[1 张图片]」 up front, as the message read while it was being sent (2026-11-10 walk).
 */
export function shownWords(logged: string) {
  const tags = logged.match(new RegExp(PICTURE, 'g'))?.length ?? 0;
  if (!tags) return logged;
  const words = wordsBeside(logged);
  return `${tr('[{n} 张图片]', { n: tags })} ${words}`.trim();
}

/** Words belong to the selected chat even while its history loads. Online, sending waits
 *  for that history. Offline, a cached card can still identify the destination for the queue. */
export function messageTargets(read: string | null, online: boolean, target: Pick<Target, 'state' | 'session' | 'card'>) {
  const card = target.state === 'live' ? target.card?.session : target.session;
  return {
    draftSession: read ?? target.session ?? null,
    sendSession: read ?? (online ? null : card ?? null),
  };
}

/**
 * Local copies of one send. `paths` are the uploads the host assigned (a new task's first
 * message logs them). `logged` is the log line that retired the send's own 「发送中」 bubble:
 * `[Image #N]` names no file, so in a running conversation that pairing, made once while the
 * send was in sight, is what ties the line back to its pictures (2026-12-08 walk).
 */
export type SentPictures = {
  machine: string;
  terminal: string;
  session?: string | null;
  files: string[];
  paths?: string[];
  id?: string;
  logged?: { at: number; text: string };
};

/** A log line's pictures kept on this phone: by exact upload path, or by the line its send was paired with. */
export function picturesFor(sent: SentPictures[], machine: string, terminal: string, session: string | null, logged: string, at?: number): string[] | null {
  const tags = logged.match(new RegExp(PICTURE, 'g'));
  if (!tags?.length) return null;
  const mine = sent.filter((s) => s.machine === machine && s.terminal === terminal && (!s.session || s.session === session));
  if (tags.every((tag) => tag.startsWith('@'))) {
    // Fast path: when every tag matches one send in order, return its stored array reference
    // directly so memoized chat rows do not redraw on unrelated renders.
    const exact = mine.find(
      (s) =>
        s.paths?.length === tags.length
        && s.files.length === tags.length
        && tags.every((tag, idx) => s.paths![idx] === tag.slice(1)),
    );
    if (exact) return exact.files;
    const files = tags.map((tag) => {
      for (const s of mine) {
        const i = s.paths?.indexOf(tag.slice(1)) ?? -1;
        if (i >= 0) return s.files[i];
      }
    });
    if (files.every((f): f is string => !!f)) return files;
  }
  const paired = mine.find((s) => s.session && s.logged && s.logged.at === at && s.logged.text === logged);
  return paired && paired.files.length === tags.length ? paired.files : null;
}

/** The send `id` was retired by the log line at `at` reading `text`; the first pairing stands. */
export function pairLogged(sent: SentPictures[], id: string, at: number, text: string): SentPictures[] {
  const i = sent.findIndex((s) => s.id === id && !s.logged);
  return i < 0 ? sent : sent.map((s, j) => (j === i ? { ...s, logged: { at, text } } : s));
}

/** The words a bubble shows next to its own thumbnails: the tags, and the count, go. */
export function wordsBeside(logged: string) {
  // Unlike delivery matching, display and long-press copy must keep the layout
  // inside each text run. Only normalize the seams where a CLI inserted a tag.
  return logged.split(new RegExp(PICTURE, 'g')).map((part) => part.trim()).filter(Boolean).join(' ');
}

/** The newest `most` sends; the ones that fall off, whose copies can go. */
export function keepNewest(sent: SentPictures[], most: number): { kept: SentPictures[]; dropped: SentPictures[] } {
  const over = Math.max(0, sent.length - most);
  return { kept: sent.slice(over), dropped: sent.slice(0, over) };
}
