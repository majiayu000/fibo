// 2026-12-10 real-device finding (L24): hold-to-talk used to prepend an unsent text box
// draft onto the spoken message and wipe the box. Hold-to-talk sends only the spoken text
// and leaves any unsent draft (text and pictures) intact.
import { expect, test } from 'bun:test';
import {
  type ChatDraftTarget,
  chatDraft,
  followChatDraft,
  forgetChatDraft,
  keepChatDraft,
  sendDraft,
  takeSavedDraft,
} from '../src/store/chatDraft';
import { sendSpoken } from '../src/ui/voiceSend';

const target = (terminal: string): ChatDraftTarget => ({
  machine: 'voice-draft-mac',
  device: 'pair-a',
  terminal,
  session: `sess-${terminal}`,
});

test('hold-to-talk sends only the spoken text and keeps the existing box draft intact', async () => {
  const chat = target('keep-draft');
  const picture = { uri: 'file:///draft.jpg', base64: 'AAAA' };
  const update = (edit: Parameters<typeof keepChatDraft>[1]) => keepChatDraft(chat, edit);
  update(() => ({ text: 'phone-walk draft keep me', pictures: [picture] }));

  const sent: string[] = [];
  const ok = await sendSpoken(update, '  帮我把首页的标题改成蓝色  ', async (text) => {
    sent.push(text);
    return true;
  });

  expect(ok).toBe(true);
  expect(sent).toEqual(['帮我把首页的标题改成蓝色']);
  expect(chatDraft(chat)).toEqual({ text: 'phone-walk draft keep me', pictures: [picture] });
  forgetChatDraft('voice-draft-mac');
});

test('a failed hold-to-talk send keeps the existing draft in the box and saves the spoken text', async () => {
  const chat = target('failed-with-draft');
  const update = (edit: Parameters<typeof keepChatDraft>[1]) => keepChatDraft(chat, edit);
  update(() => ({ text: 'phone-walk draft keep me', pictures: [] }));

  const ok = await sendSpoken(update, '帮我跑一下测试', async () => false);
  expect(ok).toBe(false);
  expect(chatDraft(chat)).toEqual({
    text: 'phone-walk draft keep me',
    pictures: [],
    saved: [{ text: '帮我跑一下测试', pictures: [] }],
  });

  // Taking the saved draft swaps cleanly without losing either.
  update(takeSavedDraft);
  expect(chatDraft(chat)).toEqual({
    text: '帮我跑一下测试',
    pictures: [],
    saved: [{ text: 'phone-walk draft keep me', pictures: [] }],
  });
  forgetChatDraft('voice-draft-mac');
});

test('a failed hold-to-talk send into an empty box puts the spoken text in the box for retry', async () => {
  const chat = target('failed-empty');
  const update = (edit: Parameters<typeof keepChatDraft>[1]) => keepChatDraft(chat, edit);

  await expect(
    sendSpoken(update, '帮我检查构建', async () => {
      throw new Error('offline');
    }),
  ).rejects.toThrow('offline');
  expect(chatDraft(chat)).toEqual({ text: '帮我检查构建', pictures: [] });
  forgetChatDraft('voice-draft-mac');
});

test('blank speech sends nothing and typing send still clears the draft as before', async () => {
  const chat = target('blank-and-typed');
  const update = (edit: Parameters<typeof keepChatDraft>[1]) => keepChatDraft(chat, edit);
  update(() => ({ text: 'typed draft', pictures: [] }));

  const sent: string[] = [];
  expect(await sendSpoken(update, '   ', async (text) => {
    sent.push(text);
    return true;
  })).toBe(false);
  expect(sent).toEqual([]);
  expect(chatDraft(chat).text).toBe('typed draft');

  await sendDraft(update, { text: 'typed draft', pictures: [] }, async () => {
    sent.push('typed draft');
    return true;
  });
  expect(sent).toEqual(['typed draft']);
  expect(chatDraft(chat)).toEqual({ text: '', pictures: [] });
  forgetChatDraft('voice-draft-mac');
});

test('a failed spoken answer keeps its question when swapped with another draft', async () => {
  const chat = target('two-questions');
  const update = (edit: Parameters<typeof keepChatDraft>[1]) => keepChatDraft(chat, edit);
  update(() => ({ text: 'blue', pictures: [], replyTo: 'second' }));
  await sendSpoken(update, 'both', async () => false, 'first');
  update(takeSavedDraft);
  expect(chatDraft(chat)).toEqual({
    text: 'both', pictures: [], replyTo: 'first',
    saved: [{ text: 'blue', pictures: [], replyTo: 'second' }],
  });
  forgetChatDraft('voice-draft-mac');
});

test('failed speech follows the conversation to an already open terminal without replacing new typing', async () => {
  const chat = target('spoken-before-resume');
  const next = { ...chat, terminal: 'resumed' };
  const failed = sendSpoken(keepChatDraft.bind(null, chat), '先看这里', async () => false, 'first');
  const stop = followChatDraft(next);
  try {
    keepChatDraft(next, () => ({ text: '补充', pictures: [] }));
    expect(await failed).toBe(false);
    expect(chatDraft(next)).toEqual({
      text: '补充', pictures: [],
      saved: [{ text: '先看这里', pictures: [], replyTo: 'first' }],
    });
    expect(chatDraft(chat).text).toBe('');
  } finally {
    stop();
    forgetChatDraft(chat.machine);
  }
});
