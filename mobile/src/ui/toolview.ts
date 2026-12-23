// A tool call's words and text as the two tool screens draw them, apart from React Native
// so `bun test` runs them. A long text comes as its two ends with a gap to fetch between
// them; what is drawn is fixed-height rows, however long the text or its lines.
import { tr } from '../i18n';

export type ToolCall = {
  id: string;
  name: string;
  kind: string;
  label: string;
  /** What the Agent said it does. */
  about?: string;
  at: number;
  took_ms?: number;
  failed: boolean;
  code?: number;
  open?: boolean;
  size?: number;
};
export type ToolText = { total: number; head: string; tail: string; tail_at: number };
export type ToolDetail = ToolCall & {
  input_kind: string;
  input: ToolText;
  output?: ToolText;
  steps?: { tool: string; label: string; unread?: boolean }[];
  note?: string;
};

export function bytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${Math.ceil(n / 1024)} KB`;
  return `${(n / (1024 * 1024)).toFixed(1)} MB`;
}

export function took(ms: number | undefined): string {
  if (ms === undefined) return '';
  if (ms < 1000) return tr('不到 1 秒');
  const s = Math.round(ms / 1000);
  if (s < 60) return tr('{s} 秒', { s });
  const m = Math.floor(s / 60);
  return s % 60 ? tr('{m} 分 {s} 秒', { m, s: s % 60 }) : tr('{m} 分钟', { m });
}

/** A step's words while it runs: what the Agent said a call does, else what it ran. */
export const stepWords = (c: ToolCall) => c.about || c.label || c.name;

/** Where a step's words give way when they do not fit. A command keeps both ends (its program
 *  and the file it ends on); a sentence keeps its start: cut in the middle, 「Ping localhost 120
 *  times, show summary」 read 「Ping localhost 1…s, show summary」 on 2026-11-26's walk. */
export const stepCut = (c: ToolCall): 'tail' | 'middle' => (c.about ? 'tail' : 'middle');

/** A turn stopped before it answered: your word is the last one, nothing runs and nothing is
 *  asked. What it did folds above an answer, and there is none, so after 停下 its calls showed
 *  nowhere (2026-11-26 walk); the chat shows them where the running block stood. A computer
 *  that says where turns were stopped (12-24) puts that line last instead, and this is false. */
export function cutShort(messages: readonly { role: string }[], running: boolean, asking: boolean): boolean {
  return !running && !asking && messages.at(-1)?.role === 'user';
}

/** The tool's own name, an MCP tool's as `server · tool`. */
export function toolName(name: string): string {
  const short = name.startsWith('mcp__') ? name.slice(5).replace('__', ' · ') : name;
  return short === 'exec' ? tr('脚本') : short === 'exec_command' || short === 'Bash' ? tr('命令') : short;
}

/** The dim line under a call: what happened to it, how long, how much. A title that already
 * names the tool leaves it out. */
export function metaWords(call: ToolCall, named = true): string {
  const ending = call.failed ? (call.code !== undefined && call.code !== 0 ? tr('失败 · 退出码 {code}', { code: call.code }) : tr('失败')) : call.open ? tr('还没有结果') : '';
  return [ending, named && call.kind !== 'command' ? toolName(call.name) : '', took(call.took_ms), call.size !== undefined && !call.open ? bytes(call.size) : ''].filter(Boolean).join(' · ');
}

/** A text as held on the phone while its page is open: the head grows towards the tail. */
export type Loaded = { total: number; head: string; tail: string; tailAt: number; chunkError?: string };

export const loaded = (t: ToolText): Loaded => ({ total: t.total, head: t.head, tail: t.tail, tailAt: t.tail_at });

/** UTF-8 bytes: the machine's offsets count bytes, the phone's strings do not. */
export function byteLength(text: string): number {
  let n = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i);
    if (c < 0x80) n += 1;
    else if (c < 0x800) n += 2;
    else if (c >= 0xd800 && c < 0xdc00) {
      n += 4;
      i++;
    } else n += 3;
  }
  return n;
}

/** Where the next stretch begins, and how much is still to fetch. */
export function headEnd(l: Loaded, known?: number): number {
  return known ?? byteLength(l.head);
}
export const missing = (l: Loaded, end: number) => Math.max(0, l.tailAt - end);

/** A fetched stretch on the end of the head, up to where the tail begins. */
export function extend(l: Loaded, text: string): Loaded {
  const left = missing(l, byteLength(l.head));
  let bytes = 0;
  let end = 0;
  // The host returns a fixed-size chunk, which may cross into the saved tail.
  // Count whole code points against its UTF-8 byte offset, not JS code units.
  for (const char of text) {
    bytes += byteLength(char);
    if (bytes > left) break;
    end += char.length;
  }
  return { ...l, head: l.head + text.slice(0, end), chunkError: undefined };
}

/** All of it, when nothing is missing; else what has come, in order. */
export const allText = (l: Loaded) => l.head + l.tail;

export type ViewRow = { kind: 'line'; text: string; tone?: 'add' | 'del' } | { kind: 'gap' };

/** Longest row drawn: a line past this goes on over the next rows, none is cut. */
export const MOST_COLUMNS = 1000;

/** A shell command read as steps: a new line after `&&`, `||` and `;`, before `|` and `|&`, outside
 * quotes. Only for reading; a copy keeps the text as it ran. A here-document stays as it is. */
export function commandSteps(text: string): string {
  if (text.includes('<<')) return text;
  let out = '';
  let quote = '';
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (c === '\\') {
      out += c + (text[++i] ?? '');
      continue;
    }
    if (quote) {
      if (c === quote) quote = '';
      out += c;
      continue;
    }
    if (c === '"' || c === "'") quote = c;
    const two = text.slice(i, i + 2);
    if (two === '&&' || two === '||') {
      out += `${two}\n`;
      i++;
      while (text[i + 1] === ' ') i++;
    } else if (c === ';' && text[i + 1] !== ';' && text[i - 1] !== ';') {
      out += ';\n';
      while (text[i + 1] === ' ') i++;
    } else if (c === '|' && text[i - 1] !== '>') {
      const pipe = two === '|&' ? two : c;
      out = `${out.trimEnd()}\n${pipe} `;
      i += pipe.length - 1;
      while (text[i + 1] === ' ') i++;
    } else out += c;
  }
  return out;
}

function pushLines(rows: ViewRow[], text: string, diff: boolean) {
  if (!text) return;
  const lines = text.split('\n');
  // A text ending in a newline has no empty last line to draw.
  if (lines.at(-1) === '') lines.pop();
  for (const raw of lines) {
    const line = raw.replaceAll('\t', '    ');
    const tone = !diff ? undefined : line.startsWith('+') ? ('add' as const) : line.startsWith('-') ? ('del' as const) : undefined;
    if (line.length <= MOST_COLUMNS) {
      rows.push({ kind: 'line', text: line, tone });
      continue;
    }
    for (let at = 0; at < line.length; ) {
      let end = Math.min(at + MOST_COLUMNS, line.length);
      // Each row is rendered separately, so keep both halves of a surrogate pair together.
      if (end < line.length && (line.codePointAt(end - 1) ?? 0) > 0xffff) end--;
      rows.push({ kind: 'line', text: line.slice(at, end), tone });
      at = end;
    }
  }
}

/** The rows of a text: head, the gap while one remains, tail. */
export function viewRows(l: Loaded, end: number, kind: string): ViewRow[] {
  const rows: ViewRow[] = [];
  const diff = kind === 'diff';
  const shown = (t: string) => (kind === 'command' ? commandSteps(t) : t);
  if (missing(l, end) > 0) {
    pushLines(rows, shown(l.head), diff);
    rows.push({ kind: 'gap' });
    pushLines(rows, shown(l.tail), diff);
  } else {
    // The saved tail can start mid-line, even inside a quoted command or a diff line.
    pushLines(rows, shown(allText(l)), diff);
  }
  return rows;
}

/**
 * A terminal's marks the phone's monospace face lacks, as ones it has: Android drew Claude's
 * `⏵⏵` as two boxes and `⏺` as an orange emoji (real phone, 2026-11-09 and 11-12).
 */
const GLYPHS: Record<string, string> = { '⏵': '▸', '⏴': '◂', '⏸': '‖', '⏺': '●' };
export const screenText = (text: string) => text.replace(/[⏵⏴⏸⏺]/g, (c) => GLYPHS[c]);

/** A whole text as rows, none wrapped. */
export const textRows = (text: string): ViewRow[] => {
  const rows: ViewRow[] = [];
  pushLines(rows, text, false);
  return rows;
};

/** How wide the longest row is drawn, in a monospace face where CJK takes two columns. */
export function columns(rows: ViewRow[]): number {
  let most = 0;
  for (const r of rows) {
    if (r.kind !== 'line') continue;
    let n = 0;
    for (let i = 0; i < r.text.length; i++) {
      // A supplementary character occupies a pair of UTF-16 units, not two wide glyphs.
      const point = r.text.codePointAt(i) ?? 0;
      n += point > 0x2e7f ? 2 : 1;
      if (point > 0xffff) i++;
    }
    if (n > most) most = n;
  }
  return most;
}

/** Whether a list of `rows` this tall opens scrolled to its end: a text that fits has no end
 * to go to, and a list told to start on its last row draws only that one. */
export const opensAtEnd = (rows: number, height: number, line: number) => rows * line > height;
