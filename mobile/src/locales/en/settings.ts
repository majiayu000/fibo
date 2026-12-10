import type { Entry } from './index';

const plural = (n: unknown, one: string, many: string) => (Number(n) === 1 ? one : many);

/** Settings, 我的, pairing, quota, to-dos, and the shared bits under them (times, dialogs). */
export const settings: Record<string, Entry> = {
  // Settings
  通知与设置: 'Notifications & settings',
  什么时候提醒我: 'When to notify me',
  推送还没接: 'Push not set up yet',
  还没做好: 'Not ready yet',
  '立即，带「允许一次」按钮': 'Right away, with an “Allow once” button',
  'Agent 问你问题停下来时': 'When an Agent stops to ask you something',
  '命令失败或 Agent 报错': 'A command fails or an Agent reports an error',
  '一轮跑完，等你看结果': 'A turn finished and waits for you',
  免打扰: 'Do not disturb',
  '23:00 – 08:00，审批除外': '23:00 – 08:00, except approvals',
  '手机提醒还没做好，这些开关现在不起作用。开着 App 时，在等你的会话排在首页最上面。':
    "Phone notifications aren't ready yet, so these switches do nothing for now. While the app is open, anything that needs you shows at the top of the home screen.",
  外观与安全: 'Appearance & security',
  外观: 'Appearance',
  语言: 'Language',
  跟随系统: 'System',
  浅色: 'Light',
  深色: 'Dark',
  允许前再确认一次: 'Confirm before allowing',
  '只对 push、rm、部署这类命令': 'Only for commands like push, rm and deploys',
  输入建议: 'Prompt suggestions',
  'Fibo {version} · 这些设置只存在这台手机上': 'Fibo {version} · These settings stay on this phone',
  '还没有记录。Claude 一轮结束、手机正开着这段对话时才计数。':
    'Nothing recorded yet. A turn counts only when Claude finishes it while this phone has the conversation open.',
  '{month} 月 {day} 日起：{turns} 轮里 {offered} 轮有建议，点用 {used} 次。': (a) =>
    `Since ${a.month}/${a.day}: ${a.offered} of ${a.turns} ${plural(a.turns, 'turn', 'turns')} had a suggestion, used ${a.used} ${plural(a.used, 'time', 'times')}.`,

  // 我的
  看全部额度: 'See all limits',
  配对新电脑: 'Pair a new computer',
  '{n} 台电脑离线': (a) => `${a.n} ${plural(a.n, 'computer', 'computers')} offline`,
  查看或移除: 'View or remove',
  额度明细: 'Limit details',
  通知: 'Notifications',

  // Pairing
  '没配上：{reason}': "Couldn't pair: {reason}",
  配对电脑: 'Pair a computer',
  '和「{name}」配对？': 'Pair with “{name}”?',
  这台电脑: 'this computer',
  '经过中继 {relay}。只在你刚在自己电脑的 Fibo 里点了「配对新手机」时才确认；别人发来的链接不要配。':
    'Through relay {relay}. Only confirm if you just chose “Pair a new phone” in Fibo on your own computer. Never pair a link someone sent you.',
  允许使用相机来扫码: 'Allow the camera to scan',
  '1. 在电脑的 Fibo 里点标题栏的手机图标': '1. In Fibo on your computer, click the phone icon in the title bar',
  '2. 选「配对新手机」，屏幕上会出现二维码': '2. Choose “Pair a new phone” and a QR code appears',
  '3. 用{here}对准它。微信和系统相机打不开这种码': "3. Scan it with {here}. WeChat and the Camera app can't open this kind of code",
  这里: 'this app',
  下一步: 'Next',
  粘贴配对链接: 'Paste pairing link',
  '手机经中继连到电脑，不用在同一个 Wi‑Fi；内容端到端加密':
    "The phone reaches your computer through the relay, so they don't need to share a Wi‑Fi. Everything is end-to-end encrypted.",

  // Limits
  额度: 'Limits',
  '来自 {name}': 'From {name}',
  '{plan} 计划': '{plan} plan',
  没有读数: 'No readings',
  断开前: 'Before disconnecting',
  '断开前 · {when}的读数': 'Before disconnecting · read {when}',
  '{when}更新': 'Updated {when}',
  '{when}的读数': 'Read {when}',
  已重置: 'Reset',
  等下次使用时更新: 'Updates next time it is used',
  '电脑没连上，也还没读到过': 'The computer is not connected and has not been read yet',
  '这一周电脑上的 Agent 都没报过额度': 'No Agent on this computer reported limits this week',
  '5 小时': '5h',
  '今天 tokens': "Today's tokens",
  '还在读日志…': 'Still reading logs…',
  '另有缓存读取 {n}': 'plus {n} cache reads',
  今天还没有用量: 'No usage today yet',

  // To-dos
  这个待办不在了: 'This to-do is gone',
  '记于 {when}': 'Noted {when}',
  你说的: 'Your words',
  怎样算做完: 'What counts as done',
  '进展 · {n}': 'Progress · {n}',
  进展: 'Progress',
  '还没有 Agent 写回进展': 'No progress from an Agent yet',
  已标记完成: 'Marked done',
  标记完成: 'Mark done',
  '记在电脑的待办里，要做时点「接着做」': 'Saved to the computer’s to-dos. Tap “Continue” when it’s time.',
  '选中的电脑暂时不能记待办。等它恢复，或手动选另一台。': 'The selected computer cannot save this to-do right now. Wait for it or choose another computer.',
  '选中的空间已不可用，请重新选择。': 'The selected workspace is no longer available. Choose a workspace again.',
  '没有能记待办的电脑：电脑要在线、更新到新版本，这台手机要有完全控制权限。':
    'No computer can take a to-do: it must be online and up to date, and this phone needs full control.',
  要做的事: 'What to do',
  一句话写清要做什么: 'Say what needs doing in one line',
  '你说的（可不填）': 'Your words (optional)',
  '背景、要求，交给 Agent 时原样带上': 'Background and requirements, passed to the Agent as written',
  '正在记…': 'Saving…',
  记下: 'Save',

  // Lock, dialogs, times
  关闭: 'Close',
  返回: 'Back',
  '电脑没读出它要做什么，打开终端看一眼更稳妥。': "The computer couldn't tell what this will do. Check the terminal first to be safe.",
  '确定允许？': 'Allow this?',
  信任这个文件夹: 'Trust this folder',
  '这个终端里没有 Agent 对话': 'No Agent conversation in this terminal',
  刚刚: 'just now',
  '{n} 分钟前': '{n} min ago',
  '{n} 小时前': (a) => `${a.n} ${plural(a.n, 'hour', 'hours')} ago`,
  '{month}月{day}日': '{month}/{day}',
  '{month}月{day}日 {time}': '{month}/{day} {time}',
  '设置没有保存，请重试': "The setting wasn't saved. Try again.",
  '无法读取本机保存的电脑，请重试。': "Couldn't read the computers saved on this phone. Try again.",
  '无法读取本机的设置或待发送消息。为保护对话，暂不打开；请重试。':
    "Couldn't read this phone's settings or unsent messages. To keep your conversations safe, Fibo stays closed; try again.",
  重试读取: 'Read again',
  正在读取本机设置: 'Reading settings on this phone',
  '未能保存「看过」标记，请重试': "Couldn't save the reviewed mark. Try again.",
};
