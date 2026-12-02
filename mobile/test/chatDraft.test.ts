import { expect, test } from 'bun:test';
import { chatDraft, keepChatDraft } from '../src/store/chatDraft';

// The box used to hold its own words: back to the home screen and in again, they were gone,
// and a deep link to another conversation on the same screen carried them along (11-18 walk).
test("what is written in a conversation's box stays with it, and is there on the way back", () => {
  const picture = { uri: 'file:///p.jpg', base64: 'AAAA' };
  keepChatDraft('mac', 'claude-1', 'session-a', { text: '先别合并，等我看完', pictures: [picture] });

  expect(chatDraft('mac', 'codex-2', 'session-b')).toEqual({ text: '', pictures: [] });
  expect(chatDraft('other-mac', 'claude-1', 'session-a')).toEqual({ text: '', pictures: [] });

  // The other conversation's box is written in and sent; the first one's is untouched.
  keepChatDraft('mac', 'codex-2', 'session-b', { text: 'hi', pictures: [] });
  keepChatDraft('mac', 'codex-2', 'session-b', { text: '', pictures: [] });

  expect(chatDraft('mac', 'claude-1', 'session-a')).toEqual({ text: '先别合并，等我看完', pictures: [picture] });
  expect(chatDraft('mac', 'codex-2', 'session-b')).toEqual({ text: '', pictures: [] });
});

test('sent, the box is empty the next time too', () => {
  keepChatDraft('mac', 'sent', 'session-c', { text: '发出去的话', pictures: [] });
  keepChatDraft('mac', 'sent', 'session-c', { text: '', pictures: [] });
  expect(chatDraft('mac', 'sent', 'session-c').text).toBe('');
});

test('switching sessions in one terminal keeps its failed send with the original conversation', () => {
  const original = { text: 'For the original session', pictures: [{ uri: 'file:///a.jpg', base64: 'AAAA' }] };
  const keepOriginal = () => keepChatDraft('mac', 'same-terminal', 'a', original);
  keepOriginal();
  expect(chatDraft('mac', 'same-terminal', 'b').text).toBe('');
  keepChatDraft('mac', 'same-terminal', 'a', { text: '', pictures: [] });
  keepChatDraft('mac', 'same-terminal', 'b', { text: 'For the next session', pictures: [] });
  // The old Composer's send fails after the new one has already accepted some text.
  keepOriginal();
  expect(chatDraft('mac', 'same-terminal', 'a')).toEqual(original);
  expect(chatDraft('mac', 'same-terminal', 'b').text).toBe('For the next session');
});

test('first recognition adopts text typed before a session was known', () => {
  const draft = { text: 'Typed while loading', pictures: [] };
  keepChatDraft('mac', 'loading', null, draft);
  const mounted = chatDraft('mac', 'loading', 'identified');
  expect(mounted).toBe(draft);
  keepChatDraft('mac', 'loading', 'identified', { ...mounted });
  expect(chatDraft('mac', 'loading', 'identified')).toEqual(mounted);
  expect(chatDraft('mac', 'loading', 'later').text).toBe('');
});
