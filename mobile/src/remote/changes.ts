// What `diff` and `file` answer (crates/fibo-remote, pinned in vectors/ops_v1.json), and which
// of the two sets of changes the 改动 page opens on.
import type { Check } from '../ui/parse';

export type DiffFile = {
  path: string;
  added: number;
  removed: number;
  status: string;
  patch: string;
  truncated?: boolean;
  /** What the computer says of this file beside its patch; absent from hosts before 12-24. */
  note?: string;
};

export type Diff = {
  cwd: string;
  branch?: string;
  files: DiffFile[];
  added: number;
  removed: number;
  truncated?: boolean;
  checks?: Check[];
  /** Names and counts only: the reply a lesser pairing gets. */
  summary?: boolean;
  /** Present when the files are this turn's: when it began, Unix seconds, 0 when not known. */
  turn_began?: number;
};

export type FileRead = {
  path: string;
  text: string;
  markdown: boolean;
  truncated?: boolean;
  /** A picture's bytes as base64, with `mime`; absent from hosts before 12-24. */
  image?: string;
  mime?: string;
  /** The picture was too large to send: this is a smaller copy. */
  shrunk?: boolean;
};

/** 这一轮: what the conversation changed this turn. 未提交: the work tree against HEAD. */
export type ChangesTab = 'turn' | 'tree';

/**
 * The changes to show. `auto` is the page opened with nothing chosen: what is uncommitted, as
 * ever, unless there is nothing to see there (all committed, or no repository) and the turn
 * did change files. A failure to read the turn then says nothing: it was not asked for.
 */
export async function openChanges(ask: (tab: ChangesTab) => Promise<Diff>, want: ChangesTab | 'auto', canTurn: boolean): Promise<{ tab: ChangesTab; diff: Diff }> {
  if (want !== 'auto') return { tab: want, diff: await ask(want) };
  const instead = async () => {
    if (!canTurn) return null;
    const turn = await ask('turn').catch(() => null);
    return turn?.files.length ? { tab: 'turn' as const, diff: turn } : null;
  };
  let tree: Diff;
  try {
    tree = await ask('tree');
  } catch (e) {
    const turn = await instead();
    if (turn) return turn;
    throw e;
  }
  return (tree.files.length ? null : await instead()) ?? { tab: 'tree', diff: tree };
}

/** Whether the stretch of work a tap came from is older than the turn shown, or another
 * conversation's: the computer has only the last turn's changes, and the page says so. */
export function fromEarlier(from: { at?: number; session?: string | null }, shown: { started?: number; session?: string | null }): boolean {
  if (from.session && shown.session && from.session !== shown.session) return true;
  return !!from.at && !!shown.started && from.at < shown.started;
}
