import { expect, test } from 'bun:test';
import { adoptChatDraft, chatDraft, keepChatDraft, sendDraft, takeSavedDraft } from '../src/store/chatDraft';

// The box used to hold its own words: back to the home screen and in again, they were gone,
// and a deep link to another conversation on the same screen carried them along (11-18 walk).
test("what is written in a conversation's box stays with it, and is there on the way back", () => {
  const picture = { uri: 'file:///p.jpg', base64: 'AAAA' };
  keepChatDraft('mac', 'claude-1', 'session-a', () => ({ text: '先别合并，等我看完', pictures: [picture] }));

  expect(chatDraft('mac', 'codex-2', 'session-b')).toEqual({ text: '', pictures: [] });
  expect(chatDraft('other-mac', 'claude-1', 'session-a')).toEqual({ text: '', pictures: [] });

  // The other conversation's box is written in and sent; the first one's is untouched.
  keepChatDraft('mac', 'codex-2', 'session-b', () => ({ text: 'hi', pictures: [] }));
  keepChatDraft('mac', 'codex-2', 'session-b', () => ({ text: '', pictures: [] }));

  expect(chatDraft('mac', 'claude-1', 'session-a')).toEqual({ text: '先别合并，等我看完', pictures: [picture] });
  expect(chatDraft('mac', 'codex-2', 'session-b')).toEqual({ text: '', pictures: [] });
});

test('sent, the box is empty the next time too', () => {
  keepChatDraft('mac', 'sent', 'session-c', () => ({ text: '发出去的话', pictures: [] }));
  keepChatDraft('mac', 'sent', 'session-c', () => ({ text: '', pictures: [] }));
  expect(chatDraft('mac', 'sent', 'session-c').text).toBe('');
});

test('switching sessions in one terminal keeps its failed send with the original conversation', () => {
  const original = { text: 'For the original session', pictures: [{ uri: 'file:///a.jpg', base64: 'AAAA' }] };
  const keepOriginal = () => keepChatDraft('mac', 'same-terminal', 'a', () => original);
  keepOriginal();
  expect(chatDraft('mac', 'same-terminal', 'b').text).toBe('');
  keepChatDraft('mac', 'same-terminal', 'a', () => ({ text: '', pictures: [] }));
  keepChatDraft('mac', 'same-terminal', 'b', () => ({ text: 'For the next session', pictures: [] }));
  // The old Composer's send fails after the new one has already accepted some text.
  keepOriginal();
  expect(chatDraft('mac', 'same-terminal', 'a')).toEqual(original);
  expect(chatDraft('mac', 'same-terminal', 'b').text).toBe('For the next session');
});

test('first recognition adopts text typed before a session was known', () => {
  const draft = { text: 'Typed while loading', pictures: [] };
  keepChatDraft('mac', 'loading', null, () => draft);
  adoptChatDraft('mac', 'loading', 'identified');
  expect(chatDraft('mac', 'loading', 'identified')).toBe(draft);
  expect(chatDraft('mac', 'loading', 'later').text).toBe('');
});

const original = { text: 'The first message', pictures: [{ uri: 'file:///first.jpg', base64: 'AAAA' }] };
const newer = { text: 'The next message', pictures: [{ uri: 'file:///next.jpg', base64: 'BBBB' }] };

function screen(terminal: string, session = 'session') {
  return {
    update: (edit: Parameters<typeof keepChatDraft>[3]) => keepChatDraft('mac', terminal, session, edit),
    read: () => chatDraft('mac', terminal, session),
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
  keepChatDraft('mac', 'pending-recognition', null, () => newer);

  reply.resolve(false);
  await sending;
  expect(oldScreen.read()).toEqual(original);
  expect(chatDraft('mac', 'pending-recognition', null)).toEqual(newer);
  adoptChatDraft('mac', 'pending-recognition', 'new-session');
  expect(chatDraft('mac', 'pending-recognition', 'new-session')).toEqual(newer);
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
