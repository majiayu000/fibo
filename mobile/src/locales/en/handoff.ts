// Handing a conversation to another Agent, and the messages on the search page.
import type { Entry } from './index';

export const handoff: Record<string, Entry> = {
  '交给 {agent} 接着做': 'Hand to {agent} to continue',
  '交给另一个 Agent': 'Hand to another agent',
  正在读原来的对话: 'Reading the original conversation',
  '会发给 {agent} 的话。它在同一个目录开新会话，原来的会话留着不动':
    'What {agent} will be told. It starts a new session in the same folder; the original session is left as it is',
  '开始后，原来的会话不再自己接着做。它读原来的记录时可能会问你一次':
    'Once it starts, the original session no longer continues by itself. It may ask you once when it reads the old log',
  '发给 {agent}，开始': 'Send to {agent} and start',
  正在开始: 'Starting…',
  重新读一遍: 'Read it again',
  '没收到回音，新会话可能已经开了；再点一次不会开出第二个': 'No answer. The new session may already be running; tapping again will not start a second one',
  '这台手机的配对权限不能开始新会话': "This phone's permission doesn't allow starting sessions",
  '标题和目录里没有找到': 'Nothing in titles or folders',
  消息: 'Messages',
  '消息 · {name}': 'Messages · {name}',
  正在搜消息: 'Searching messages',
  '你：': 'You: ',
  没有消息提到它: 'No messages mention it',
  '没连上，搜不了这台的消息': "Not connected, so its messages can't be searched",
  '连上后会搜这台的消息': 'Its messages are searched once connected',
  '没搜成：{why}': "Couldn't search: {why}",
  更早的消息: 'Older messages',
};
