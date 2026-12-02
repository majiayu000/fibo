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
const read = () => cachedChat<HistoryMessage>('host', 'terminal');
cacheChat('host', 'terminal', 'original', [message]);
const before = read()?.session;
await readChatPage(async () => { throw new Error('offline'); }, { session: 'original' }, 'old').catch(() => undefined);
const offline = read()?.session;
const page = await readChatPage(async () => ({
  session: 'original', generation: 'new', messages: [] as HistoryMessage[], more: false,
}), { session: 'original', after: message.seq }, 'old');
if (page.reset) cacheChat('host', 'terminal', page.session, page.messages);
const cleared = read();
cacheChat('host', 'terminal', 'replacement', [{ ...message, text: 'New conversation' }]);
console.log(JSON.stringify({ before, offline, cleared, newSession: read()?.session }));
