import { expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';

const read = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8');

test('a conversation has one thing at its top right: 完成, not a bar above the composer', () => {
  const chat = read('../src/app/chat.tsx');
  const uses = chat.match(/<ChatCompletion\b/g);
  expect(uses).toHaveLength(1);
  const nav = chat.slice(chat.indexOf('<ChatNav'), chat.indexOf('<ElsewhereLine'));
  expect(nav).toContain('right={');
  expect(nav).toContain('<ChatCompletion key={displayedTurn}');
  const header = read('../src/ui/chatnav.tsx');
  for (const gone of ['改动', '终端最后几行']) expect(header).not.toContain(gone);
});

test('the terminal and the changes keep a way in from where they are needed', () => {
  const chat = read('../src/app/chat.tsx');
  // A question the phone cannot read, and an Agent that never came up.
  for (const panel of ['WaitPanel', 'LaunchPanel']) {
    const at = chat.indexOf(`<${panel}`);
    expect(chat.slice(at, chat.indexOf('/>', at))).toContain('onTerminal={term.open}');
  }
  expect(read('../src/app/tools.tsx')).toContain("pathname: '/diff'");
});
