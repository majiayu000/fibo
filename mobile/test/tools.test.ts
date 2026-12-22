// A tool's text as the phone holds and draws it: bytes against the machine's offsets, the gap
// between head and tail, rows of one height however long a line is.
import { describe, expect, test } from 'bun:test';
import { allText, byteLength, screenText, bytes, columns, commandSteps, cutShort, extend, loaded, metaWords, missing, MOST_COLUMNS, opensAtEnd, stepCut, stepWords, textRows, took, toolName, viewRows } from '../src/ui/toolview';

const utf8 = (s: string) => new TextEncoder().encode(s).length;

describe('a terminal in its sheet', () => {
  test('opens at the end only when it does not fit', () => {
    expect(opensAtEnd(12, 440, 19)).toBe(false);
    expect(opensAtEnd(40, 440, 19)).toBe(true);
  });
});

describe('words for a call', () => {
  test('sizes and times', () => {
    expect([bytes(512), bytes(1025), bytes(3 * 1024 * 1024)]).toEqual(['512 B', '2 KB', '3.0 MB']);
    expect([took(undefined), took(0), took(2500), took(125_000), took(120_000)]).toEqual(['', '不到 1 秒', '3 秒', '2 分 5 秒', '2 分钟']);
  });
  test('names read as people say them', () => {
    expect(toolName('mcp__playwright__browser_navigate')).toBe('playwright · browser_navigate');
    expect([toolName('exec'), toolName('exec_command'), toolName('Read')]).toEqual(['脚本', '命令', 'Read']);
  });
  test('a failure comes first, with its code when it has one', () => {
    const c = { id: 'a', name: 'Bash', kind: 'command', label: 'x', at: 1, took_ms: 3000, size: 2048 };
    expect(metaWords({ ...c, failed: true, code: 101 })).toBe('失败 · 退出码 101 · 3 秒 · 2 KB');
    expect(metaWords({ ...c, failed: true })).toBe('失败 · 3 秒 · 2 KB');
    expect(metaWords({ ...c, failed: false })).toBe('3 秒 · 2 KB');
    expect(metaWords({ ...c, failed: false, open: true })).toBe('还没有结果 · 3 秒');
    expect(metaWords({ ...c, failed: false }, false)).toBe('3 秒 · 2 KB');
  });
});

describe('a running step in its one line', () => {
  const call = { id: 'a', name: 'Bash', kind: 'command', label: 'ping -c 120 127.0.0.1 | tail -3', at: 1, failed: false };
  test('a sentence keeps its start, a command both ends', () => {
    // 2026-11-26 walk: cut in the middle, the sentence lost the number it was about.
    const said = { ...call, about: 'Ping localhost 120 times, show summary' };
    expect([stepWords(said), stepCut(said)]).toEqual(['Ping localhost 120 times, show summary', 'tail']);
    expect([stepWords(call), stepCut(call)]).toEqual(['ping -c 120 127.0.0.1 | tail -3', 'middle']);
    expect(stepWords({ ...call, label: '' })).toBe('Bash');
  });
});

describe('a turn stopped before it answered', () => {
  const asked = [{ role: 'agent' }, { role: 'user' }];
  test('its work shows where the running block stood', () => {
    // 2026-11-26 walk: after 停下 the stopped stretch folded nowhere and vanished.
    expect(cutShort(asked, false, false)).toBe(true);
  });
  test('not while it runs, asks you something, or has answered', () => {
    expect(cutShort(asked, true, false)).toBe(false);
    expect(cutShort(asked, false, true)).toBe(false);
    expect(cutShort([...asked, { role: 'agent' }], false, false)).toBe(false);
    expect(cutShort([], false, false)).toBe(false);
  });
});

describe('a long text in pieces', () => {
  test('bytes counted as the machine counts them', () => {
    for (const s of ['abc', '中文', '🙂x', 'é', '"\\\n', '𠀋中🙂']) expect(byteLength(s)).toBe(utf8(s));
  });
  test('the head grows to the tail and nothing is lost', () => {
    const whole = 'head\n中段一\n中段二\ntail\n';
    const head = 'head\n';
    const tail = 'tail\n';
    const tailAt = utf8(whole) - utf8(tail);
    let l = loaded({ total: utf8(whole), head, tail, tail_at: tailAt });
    let end = byteLength(head);
    expect(missing(l, end)).toBe(tailAt - end);
    const rows = viewRows(l, end, 'text');
    expect(rows.map((r) => r.kind)).toEqual(['line', 'gap', 'line']);
    for (const piece of ['中段一\n', '中段二\n']) {
      l = extend(l, piece);
      end += utf8(piece);
    }
    expect(missing(l, end)).toBe(0);
    expect(allText(l)).toBe(whole);
    expect(viewRows(l, end, 'text').every((r) => r.kind === 'line')).toBe(true);
  });
  test.each(['中段🧪\n', '中段🧪\n结', '中段🧪\n结尾é\n'])('a fetched chunk may overlap the saved tail: %s', (chunk) => {
    const head = '头🙂\n';
    const tail = '结尾é\n';
    const whole = head + '中段🧪\n' + tail;
    const text = loaded({ total: utf8(whole), head, tail, tail_at: utf8(whole) - utf8(tail) });
    const fetched = extend(text, chunk);
    expect(allText(fetched)).toBe(whole);
    expect(byteLength(fetched.head)).toBe(text.tailAt);
    expect(missing(fetched, utf8(head) + utf8(chunk))).toBe(0);
  });
  for (const { kind, head, middle, tail } of [
    { kind: 'text', head: 'start ', middle: '中文🙂', tail: ' end\n' },
    { kind: 'diff', head: '+value', middle: ' = 3 ', tail: '- 1\n' },
    { kind: 'command', head: "echo 'a", middle: ' and ', tail: "b && c' | cat" },
  ]) {
    test(`fully fetched ${kind} renders like a single reply when the tail starts mid-line`, () => {
      const whole = head + middle + tail;
      const total = utf8(whole);
      const l = loaded({ total, head, tail, tail_at: utf8(head + middle) });
      expect(viewRows(l, utf8(head), kind).some((r) => r.kind === 'gap')).toBe(true);
      const full = loaded({ total, head: whole, tail: '', tail_at: total });
      // The final fetch reaches into the tail. The screen uses its next offset.
      expect(viewRows(extend(l, middle + tail), total, kind)).toEqual(viewRows(full, total, kind));
    });
  }
  test('a successful retry clears the failed stretch even before the entire gap is filled', () => {
    const output = { ...loaded({ total: 9, head: 'a', tail: 'z', tail_at: 8 }), chunkError: 'offline' };
    const input = { ...output, chunkError: 'other error' };
    const partial = extend(output, '中');
    expect(partial.chunkError).toBeUndefined();
    expect(missing(partial, byteLength(partial.head))).toBe(4);
    expect(input.chunkError).toBe('other error');
    expect(output.chunkError).toBe('offline');
    const full = extend(output, '中🙂z');
    expect(full.chunkError).toBeUndefined();
    expect(allText(full)).toBe('a中🙂z');
  });
  test('a whole short text has no gap and no extra empty row', () => {
    const l = loaded({ total: 4, head: 'a\nb\n', tail: '', tail_at: 4 });
    expect(viewRows(l, 4, 'text')).toEqual([
      { kind: 'line', text: 'a', tone: undefined },
      { kind: 'line', text: 'b', tone: undefined },
    ]);
  });
});

describe('rows', () => {
  test('a diff colours its lines, other text does not', () => {
    const l = loaded({ total: 8, head: '- a\n+ b\nc\n', tail: '', tail_at: 10 });
    const tones = (kind: string) => viewRows(l, 10, kind).map((r) => (r.kind === 'line' ? r.tone : null));
    expect(tones('diff')).toEqual(['del', 'add', undefined]);
    expect(tones('text')).toEqual([undefined, undefined, undefined]);
  });
  test('a very long line goes on over many rows, none cut and none too wide', () => {
    const line = 'x'.repeat(MOST_COLUMNS * 2 + 5);
    const rows = viewRows(loaded({ total: line.length, head: line, tail: '', tail_at: line.length }), line.length, 'text');
    expect(rows.length).toBe(3);
    expect(rows.map((r) => (r.kind === 'line' ? r.text : '')).join('')).toBe(line);
    expect(columns(rows)).toBe(MOST_COLUMNS);
  });
  test.each(['🙂', '𠮷'])('each wrapped row is valid UTF-8 on its own: %s', (glyph) => {
    const line = '+' + 'x'.repeat(MOST_COLUMNS - 2) + glyph + 'end';
    const size = utf8(line);
    const tool = viewRows(loaded({ total: size, head: line, tail: '', tail_at: size }), size, 'diff');
    for (const rows of [tool, textRows(line)]) {
      const parts = rows.map((r) => (r.kind === 'line' ? r.text : ''));
      for (const part of parts) {
        expect(new TextDecoder().decode(new TextEncoder().encode(part))).toBe(part);
        expect(part.length).toBeLessThanOrEqual(MOST_COLUMNS);
      }
      expect(parts.join('')).toBe(line);
    }
    expect(tool.every((r) => r.kind === 'line' && r.tone === 'add')).toBe(true);
  });
  test('one wide character counts once even when it uses two UTF-16 units', () => {
    const text = 'a𠮷中🙂';
    expect(columns(textRows(text))).toBe(7);
    expect(columns(textRows('𠮷'.repeat(20)))).toBe(40);
    expect(columns(textRows('abcde\n𠮷🙂\n'))).toBe(5);
    const row = loaded({ head: '𠮷', tail: '🙂a', total: 10, tail_at: 5 });
    expect(columns(viewRows(row, 4, 'text'))).toBe(3);
    expect(columns(viewRows(extend(row, 'x'), 5, 'text'))).toBe(6);
  });
  test('CJK takes two columns, tabs four', () => {
    expect(columns([{ kind: 'line', text: '中文a' }])).toBe(5);
    const rows = viewRows(loaded({ total: 2, head: '\tx', tail: '', tail_at: 2 }), 2, 'text');
    expect(rows[0]).toEqual({ kind: 'line', text: '    x', tone: undefined });
  });
  test('two hundred thousand lines stay cheap to lay out', () => {
    const big = 'a line of ordinary output\n'.repeat(200_000);
    const started = performance.now();
    const rows = viewRows(loaded({ total: big.length, head: big, tail: '', tail_at: big.length }), big.length, 'text');
    expect(rows.length).toBe(200_000);
    expect(performance.now() - started).toBeLessThan(500);
  });
});

describe('commandSteps', () => {
  test('a chained command reads a step a line', () => {
    expect(commandSteps('cd /a && FOO=1 cargo test 2>&1 | tail -3; echo done')).toBe('cd /a &&\nFOO=1 cargo test 2>&1\n| tail -3;\necho done');
  });
  test('a combined output pipe stays one operator, even across a saved tail', () => {
    const head = 'cargo test |';
    const tail = '&  tail -3';
    const total = utf8(head + tail);
    const text = loaded({ total, head, tail, tail_at: utf8(head) });
    expect(viewRows(text, utf8(head), 'command')).toEqual([
      { kind: 'line', text: 'cargo test', tone: undefined },
      { kind: 'line', text: '|& tail -3', tone: undefined },
    ]);
    expect(allText(text)).toBe(head + tail);
    expect(commandSteps('build|&filter | sort')).toBe('build\n|& filter\n| sort');
    expect(commandSteps("echo 'x |& y' || echo ok")).toBe("echo 'x |& y' ||\necho ok");
  });
  test('quotes, a here-document and a redirect stay whole', () => {
    expect(commandSteps(`git commit -m 'a && b; c | d'`)).toBe(`git commit -m 'a && b; c | d'`);
    expect(commandSteps('cat <<E\na && b\nE')).toBe('cat <<E\na && b\nE');
    expect(commandSteps('echo x >| f')).toBe('echo x >| f');
  });
});

test('terminal text is one row a line, however long the line', () => {
  const long = 'Bash(cd /tmp; R=x; for f in a b c; do cat "$f"; done)'.repeat(4);
  expect(textRows(`${long}\n\n中文\n`)).toEqual([{ kind: 'line', text: long, tone: undefined }, { kind: 'line', text: '', tone: undefined }, { kind: 'line', text: '中文', tone: undefined }]);
});

test('draws the marks the phone font lacks as ones it has', () => {
  // Real phone 2026-11-12: `⏵⏵` as two boxes, `⏺` as an orange emoji.
  expect(screenText('⏵⏵ bypass permissions on\n⏺ done\n⏸ manual mode on')).toBe('▸▸ bypass permissions on\n● done\n‖ manual mode on');
});
