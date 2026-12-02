// Work with the real cache and a stand-in for the phone's documents directory.
import { mock } from 'bun:test';
import { rn } from '../rn';
import { readChatPage, type HistoryMessage } from '../../src/remote/chatHistory';

const files = new Map<string, string>();
class Directory {
  exists = true;
  constructor(_parent: string, public name: string) {}
  list() { return []; }
}
class File {
  key: string;
  constructor(dir: Directory, name: string) { this.key = dir.name + '/' + name; }
  get exists() { return files.has(this.key); }
  create() { files.set(this.key, ''); }
  writeSync(text: string) { files.set(this.key, text); }
  textSync() { return files.get(this.key)!; }
  delete() { files.delete(this.key); }
}
mock.module('react-native', () => rn({ Platform: { OS: 'ios' } }));
mock.module('expo-file-system', () => ({ Directory, File, Paths: { document: 'fixture' } }));
const { cacheChat, cachedChat } = await import('../../src/store/chatCache');
const message = { seq: 21, at: 100, role: 'user', text: 'First message' };
const read = () => cachedChat<HistoryMessage>('host', 'terminal', 'phone');
cacheChat('host', 'terminal', 'original', [message], 'phone');
const before = read()?.session;
await readChatPage(async () => { throw new Error('offline'); }, { session: 'original' }, 'old').catch(() => undefined);
const offline = read()?.session;
const page = await readChatPage(async () => ({
  session: 'original', generation: 'new', messages: [] as HistoryMessage[], more: false,
}), { session: 'original', after: message.seq }, 'old');
if (page.reset) cacheChat('host', 'terminal', page.session, page.messages, 'phone');
const cleared = read();
cacheChat('host', 'terminal', 'replacement', [{ ...message, text: 'New conversation' }], 'phone');
const newSession = read()?.session;

// An old file is still on disk when the app is first updated.
files.set('chat-cache/host-legacy.json', JSON.stringify({ session: 'old', messages: [message], saved: 100 }));
const legacy = cachedChat('host', 'legacy', 'phone');
const newPair = () => cachedChat<HistoryMessage>('host', 'terminal', 'new-phone');
const beforeNewHistory = newPair();
cacheChat('host', 'terminal', 'replacement', [{ ...message, text: 'Confirmed history' }], 'new-phone');
cacheChat('host', 'terminal', 'replacement', [], 'phone');
const previousPairCleared = read();
const currentAfterClear = newPair()?.messages[0]?.text;
cacheChat('host', 'terminal', 'replacement', [message], 'phone');
const currentHistory = newPair()?.messages[0]?.text;
const unpaired = cachedChat('host', 'terminal', undefined);
const fileCount = files.size;
cacheChat('host', 'unpaired', 'pending', [message], undefined);
const unpairedWrote = files.size !== fileCount;
console.log(JSON.stringify({ history: { before, offline, cleared, newSession }, pairing: {
  legacy, beforeNewHistory, previousPairCleared, currentAfterClear, currentHistory, unpaired, unpairedWrote,
} }));
