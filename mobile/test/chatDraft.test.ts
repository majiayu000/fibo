import { expect, test } from 'bun:test';
import {
  type ChatDraftTarget,
  MAX_CHAT_DRAFTS,
  MAX_DRAFT_PICTURE_BYTES,
  MAX_SAVED_DRAFTS,
  adoptChatDraft,
  chatDraft,
  editDraftText,
  forgetChatDraft,
  gatherChatDraft,
  keepChatDraft,
  sendDraft,
  takeSavedDraft,
} from '../src/store/chatDraft';

const target = (terminal: string, session: string | null, device = 'pair-a', machine = 'mac'): ChatDraftTarget =>
  ({ machine, device, terminal, session });

test('offline edits cannot detach an answer or redirect it to a replacement question', () => {
  const initial = { text: 'both', pictures: [], replyTo: 'first' };
  const edited = editDraftText(initial, 'all four', undefined, true);
  expect(edited).toEqual({ ...initial, text: 'all four' });
  expect(editDraftText(edited, 'compare all four', 'second', true).replyTo).toBe('first');
  expect(editDraftText(edited, 'compare all four', 'second', false).replyTo).toBe('second');
  const cleared = editDraftText(edited, '', undefined, true);
  expect(editDraftText(cleared, 'note', undefined, true).replyTo).toBeUndefined();
  expect(editDraftText(cleared, 'answer', 'first', true).replyTo).toBe('first');
});

// The box used to hold its own words: back to the home screen and in again, they were gone,
// and a deep link to another conversation on the same screen carried them along (11-18 walk).
test("what is written in a conversation's box stays with it, and is there on the way back", () => {
  const picture = { uri: 'file:///p.jpg', base64: 'AAAA' };
  keepChatDraft(target('claude-1', 'session-a'), () => ({ text: '先别合并，等我看完', pictures: [picture] }));

  expect(chatDraft(target('codex-2', 'session-b'))).toEqual({ text: '', pictures: [] });
  expect(chatDraft(target('claude-1', 'session-a', 'pair-a', 'other-mac'))).toEqual({ text: '', pictures: [] });

  // The other conversation's box is written in and sent; the first one's is untouched.
  keepChatDraft(target('codex-2', 'session-b'), () => ({ text: 'hi', pictures: [] }));
  keepChatDraft(target('codex-2', 'session-b'), () => ({ text: '', pictures: [] }));

  expect(chatDraft(target('claude-1', 'session-a'))).toEqual({ text: '先别合并，等我看完', pictures: [picture] });
  expect(chatDraft(target('codex-2', 'session-b'))).toEqual({ text: '', pictures: [] });
});

test('sent, the box is empty the next time too', () => {
  keepChatDraft(target('sent', 'session-c'), () => ({ text: '发出去的话', pictures: [] }));
  keepChatDraft(target('sent', 'session-c'), () => ({ text: '', pictures: [] }));
  expect(chatDraft(target('sent', 'session-c')).text).toBe('');
});

test('switching sessions in one terminal keeps its failed send with the original conversation', () => {
  const original = { text: 'For the original session', pictures: [{ uri: 'file:///a.jpg', base64: 'AAAA' }] };
  const keepOriginal = () => keepChatDraft(target('same-terminal', 'a'), () => original);
  keepOriginal();
  expect(chatDraft(target('same-terminal', 'b')).text).toBe('');
  keepChatDraft(target('same-terminal', 'a'), () => ({ text: '', pictures: [] }));
  keepChatDraft(target('same-terminal', 'b'), () => ({ text: 'For the next session', pictures: [] }));
  // The old Composer's send fails after the new one has already accepted some text.
  keepOriginal();
  expect(chatDraft(target('same-terminal', 'a'))).toEqual(original);
  expect(chatDraft(target('same-terminal', 'b')).text).toBe('For the next session');
});

test('first recognition adopts text typed before a session was known', () => {
  const draft = { text: 'Typed while loading', pictures: [] };
  keepChatDraft(target('loading', null), () => draft);
  adoptChatDraft(target('loading', 'identified'));
  expect(chatDraft(target('loading', 'identified'))).toBe(draft);
  expect(chatDraft(target('loading', 'later')).text).toBe('');
});

const original = { text: 'The first message', pictures: [{ uri: 'file:///first.jpg', base64: 'AAAA' }] };
const newer = { text: 'The next message', pictures: [{ uri: 'file:///next.jpg', base64: 'BBBB' }] };

function screen(terminal: string, session = 'session', device = 'pair-a') {
  const chat = target(terminal, session, device);
  return {
    update: (edit: Parameters<typeof keepChatDraft>[1]) => keepChatDraft(chat, edit),
    read: () => chatDraft(chat),
  };
}

test('a late failure preserves newer words and pictures, including after opening the same chat again', async () => {
  const oldScreen = screen('reopened');
  oldScreen.update(() => original);
  const reply = Promise.withResolvers<boolean>();
  const sending = sendDraft(oldScreen.update, original, () => reply.promise);
  expect(oldScreen.read()).toEqual({ text: '', pictures: [] });

  const reopened = screen('reopened');
  reopened.update(() => newer);
  reply.resolve(false);
  await sending;
  expect(reopened.read()).toEqual({ ...newer, saved: [original] });

  reopened.update(takeSavedDraft);
  expect(reopened.read()).toEqual({ ...original, saved: [newer] });
  reopened.update(takeSavedDraft);
  expect(reopened.read()).toEqual({ ...newer, saved: [original] });
});

test('a failure restores itself even after leaving if the current box is empty', async () => {
  const oldScreen = screen('empty-after-leaving');
  oldScreen.update(() => original);
  const reply = Promise.withResolvers<boolean>();
  const sending = sendDraft(oldScreen.update, original, () => reply.promise);
  const other = screen('empty-after-leaving', 'other');
  other.update(() => newer);

  reply.resolve(false);
  await sending;
  expect(screen('empty-after-leaving').read()).toEqual(original);
  expect(other.read()).toEqual(newer);
});

test('a success leaves the next draft and the previous saved drafts intact', async () => {
  const chat = screen('successful-send');
  chat.update(() => ({ ...original, saved: [newer] }));
  const reply = Promise.withResolvers<boolean>();
  const sending = sendDraft(chat.update, original, () => reply.promise);
  chat.update((current) => ({ ...current, text: 'Next text' }));
  reply.resolve(true);
  await sending;
  expect(chat.read()).toEqual({ text: 'Next text', pictures: [], saved: [newer] });
  chat.update((current) => ({ ...current, text: '' }));
  chat.update(takeSavedDraft);
  expect(chat.read()).toEqual(newer);
});

test('an old send cannot adopt a draft from a newly unrecognized terminal', async () => {
  const oldScreen = screen('pending-recognition');
  const reply = Promise.withResolvers<boolean>();
  const sending = sendDraft(oldScreen.update, original, () => reply.promise);
  keepChatDraft(target('pending-recognition', null), () => newer);

  reply.resolve(false);
  await sending;
  expect(oldScreen.read()).toEqual(original);
  expect(chatDraft(target('pending-recognition', null))).toEqual(newer);
  adoptChatDraft(target('pending-recognition', 'new-session'));
  expect(chatDraft(target('pending-recognition', 'new-session'))).toEqual(newer);
});

test('a picture alone is still a newer draft and rejected sends recover', async () => {
  const chat = screen('new-picture');
  const reply = Promise.withResolvers<boolean>();
  const sending = sendDraft(chat.update, original, () => reply.promise);
  const imageOnly = { text: '', pictures: newer.pictures };
  chat.update(() => imageOnly);

  reply.reject(new Error('connection closed'));
  await expect(sending).rejects.toThrow('connection closed');
  expect(chat.read()).toEqual({ ...imageOnly, saved: [original] });
});

test('re-pairing leaves current text, pictures and recovered drafts with their originating device', async () => {
  const previous = screen('same-paired-terminal');
  const replacement = screen('same-paired-terminal', 'session', 'pair-b');
  previous.update(() => original);
  expect(replacement.read()).toEqual({ text: '', pictures: [] });

  const reply = Promise.withResolvers<boolean>();
  const sending = sendDraft(previous.update, original, () => reply.promise);
  replacement.update(() => newer);
  previous.update(() => ({ text: 'Next on A', pictures: [] }));
  reply.resolve(false);
  await sending;

  expect(replacement.read()).toEqual(newer);
  expect(previous.read()).toEqual({ text: 'Next on A', pictures: [], saved: [original] });
  previous.update(takeSavedDraft);
  expect(screen('same-paired-terminal').read().pictures).toEqual(original.pictures);
});

test('first recognition adopts a loose draft only for the same device', () => {
  const loose = target('same-unrecognized-pane', null);
  const known = target('same-unrecognized-pane', 'known');
  const replaced = { ...known, device: 'pair-b' };
  const unpaired = { ...loose, device: undefined };
  keepChatDraft(loose, () => original);
  keepChatDraft(unpaired, () => newer);
  adoptChatDraft(replaced);
  expect(chatDraft(replaced).text).toBe('');
  expect(chatDraft(unpaired).text).toBe('');
  expect(chatDraft(loose)).toBe(original);
  adoptChatDraft(known);
  expect(chatDraft(known)).toBe(original);
});

test('draft store evicts least-recently-updated entries past MAX_CHAT_DRAFTS', () => {
  const machine = 'lru-count-mac';
  for (let i = 0; i < MAX_CHAT_DRAFTS + 5; i++) {
    keepChatDraft(target(`t-${i}`, `s-${i}`, 'pair-a', machine), () => ({ text: `msg-${i}`, pictures: [] }));
  }
  // Earliest 5 drafts were evicted; the newest MAX_CHAT_DRAFTS stay.
  expect(chatDraft(target('t-0', 's-0', 'pair-a', machine)).text).toBe('');
  expect(chatDraft(target('t-4', 's-4', 'pair-a', machine)).text).toBe('');
  expect(chatDraft(target('t-5', 's-5', 'pair-a', machine)).text).toBe('msg-5');
  expect(chatDraft(target(`t-${MAX_CHAT_DRAFTS + 4}`, `s-${MAX_CHAT_DRAFTS + 4}`, 'pair-a', machine)).text).toBe(`msg-${MAX_CHAT_DRAFTS + 4}`);
  forgetChatDraft(machine);
});

test('draft store evicts oldest image-heavy drafts when base64 budget is exceeded', () => {
  const machine = 'lru-img-mac';
  const big = 'A'.repeat(Math.floor(MAX_DRAFT_PICTURE_BYTES * 0.45));
  const t1 = target('img-1', 's1', 'pair-a', machine);
  const t2 = target('img-2', 's2', 'pair-a', machine);
  const t3 = target('img-3', 's3', 'pair-a', machine);
  keepChatDraft(t1, () => ({ text: 'first', pictures: [{ uri: 'file:///1.jpg', base64: big }] }));
  keepChatDraft(t2, () => ({ text: 'second', pictures: [{ uri: 'file:///2.jpg', base64: big }] }));
  keepChatDraft(t3, () => ({ text: 'third', pictures: [{ uri: 'file:///3.jpg', base64: big }] }));
  // t1 + t2 + t3 > budget, so oldest t1 is evicted while t2 and t3 fit.
  expect(chatDraft(t1).text).toBe('');
  expect(chatDraft(t2).text).toBe('second');
  expect(chatDraft(t3).text).toBe('third');
  forgetChatDraft(machine);
});

test('saved failed-send queue is bounded to MAX_SAVED_DRAFTS per conversation', async () => {
  const machine = 'saved-cap-mac';
  const chat = target('cap-term', 'cap-sess', 'pair-a', machine);
  const update = (edit: Parameters<typeof keepChatDraft>[1]) => keepChatDraft(chat, edit);
  for (let i = 0; i < MAX_SAVED_DRAFTS + 3; i++) {
    const attempt = { text: `fail-${i}`, pictures: [] };
    const reply = Promise.withResolvers<boolean>();
    const p = sendDraft(update, attempt, () => reply.promise);
    update((c) => ({ ...c, text: 'typing next' }));
    reply.resolve(false);
    await p;
  }
  const saved = chatDraft(chat).saved ?? [];
  expect(saved).toHaveLength(MAX_SAVED_DRAFTS);
  expect(saved.map((d) => d.text)).toEqual(
    Array.from({ length: MAX_SAVED_DRAFTS }, (_, i) => `fail-${i + 3}`),
  );
  forgetChatDraft(machine);
});

test('forgetChatDraft clears only the targeted machine', () => {
  const a1 = target('t1', 's1', 'pair-a', 'forget-a');
  const a2 = target('t2', null, 'pair-a', 'forget-a');
  const b1 = target('t1', 's1', 'pair-a', 'forget-b');
  keepChatDraft(a1, () => ({ text: 'gone 1', pictures: [] }));
  keepChatDraft(a2, () => ({ text: 'gone 2', pictures: [] }));
  keepChatDraft(b1, () => ({ text: 'stay', pictures: [] }));
  forgetChatDraft('forget-a');
  expect(chatDraft(a1).text).toBe('');
  expect(chatDraft(a2).text).toBe('');
  expect(chatDraft(b1).text).toBe('stay');
  forgetChatDraft('forget-b');
});

test('words for a conversation follow it from every terminal it has left, and no other', () => {
  const at = (terminal: string, session: string | null = 'gone') => ({ machine: 'follows', device: 'pair', terminal, session });
  keepChatDraft(at('old'), (d) => ({ ...d, text: 'half' }));
  keepChatDraft(at('old', 'else'), (d) => ({ ...d, text: 'not mine' }));
  gatherChatDraft(at('new'));
  expect(chatDraft(at('new')).text).toBe('half');
  expect(chatDraft(at('old')).text).toBe('');
  expect(chatDraft(at('old', 'else')).text).toBe('not mine');
});
