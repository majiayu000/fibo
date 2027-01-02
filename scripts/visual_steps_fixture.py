"""Todos cut into steps for visual-fixture.py (MOORING_FIXTURE_STEPS), written the way a
conversation writes them: with the `fibo step` command, against the fixture's own host."""
import json, os, shlex, subprocess, time

# (todo, space, [(step, flags…)]). Sessions are named by the title the sidebar shows.
SMALL = [
    ('标签名恢复后不再变', 's0', [
        ('查原因', '--session', 'p1', '--done', '标签名取自第一句话'),
        ('改取名', '--session', 'p1', '--after', '查原因', '--done', '只在建标签时取一次', '--left', '旧标签没改'),
        ('重测', '--session', 'p4', '--after', '改取名'),
    ]),
    ('三项修复一起上线', 's0', [
        ('取帧', '--session', 'p2', '--done', '七次都对'),
        ('确认卡', '--session', 'p1', '--done', '合进测试分支'),
        ('节点尺寸', '--session', 'p2', '--done', '两种比例都过', '--left', '竖拍没测到'),
        ('部署', '--session', 'p1', '--after', '取帧,确认卡,节点尺寸', '--wait', '部署单差 1 个人批准，别的会话不用再催。'),
        ('取帧实测', '--session', 'p2', '--after', '部署'),
        ('确认卡实测', '--session', 'p1', '--after', '部署'),
        ('尺寸实测', '--after', '部署'),
    ]),
    ('问答答对能不能无限', 's2', [
        ('改好', '--session', 'p2', '--done', '开发环境测过'),
        ('部署第二单', '--session', 'p2', '--after', '改好,三项修复一起上线/部署'),
        ('问几句实测', '--after', '改好', '--ask', '问三句要花最多 30 积分，准不准？现在余额 1400。不准就只测不花积分的那条路。',
         '--way', '准，问三句', '--way', '只测不花积分的', '--way', '先放着'),
    ]),
    ('节日短片的文案', 's3', [
        ('写正文', '--session', 'p2', '--done', '主帖写好了'),
        ('补一句', '--session', 'p1', '--after', '写正文', '--ask', '空着一句要你写：最近哪个项目返工最多，大概花了多少？'),
    ]),
    ('退出后标签名留不留', 's0', [('定规则', '--session', 'p0')]),
    ('项目说明补上安装步骤', 's1', [
        ('写说明', '--session', 'p2', '--done', '三个系统都写了'),
        ('照着装一遍', '--session', 'p1', '--after', '写说明', '--done', '新机器上装通了'),
    ]),
]
LONG = ['定口径', '拉数据', '去重', '对账', '画表', '写结论', '发出去']
MANY = [
    ('每周用量周报', 's1', [(name, *(('--after', LONG[i - 1]) if i else ()), *(('--done', '好了') if i < 3 else ()), '--session', 'p2')
                      for i, name in enumerate(LONG)]),
    ('写、查、配图同时走', 's2', [
        ('写初稿', '--session', 'p1', '--done', '一千字'),
        ('核对数字', '--session', 'p2', '--after', '写初稿', '--done', '改了两处'),
        ('改稿', '--session', 'p1', '--after', '核对数字'),
        ('配图', '--session', 'p2', '--after', '写初稿'),
        ('发布', '--after', '改稿,配图'),
    ]),
    ('清理旧分支', 's4', [('列清单', '--session', 'p2')]),
    ('换新的打包机', 's4', [('装环境'), ('跑一次', '--after', '装环境')]),
]


def fibo(binary, root, *args, terminal='p2'):
    env = {'PATH': '/usr/bin:/bin', 'HOME': str(root / 'home'), 'LANG': 'zh_CN.UTF-8', 'MOORING_LANG': 'zh'}
    # What a conversation in that terminal has around it: whose words these are.
    env['MOORING_TERMINAL'] = env['FIBO_TERMINAL'] = terminal
    run = subprocess.run([str(binary), *args, '--runtime', str(root / 'runtime')], env=env,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=20)
    assert run.returncode == 0, f'{args}: {run.stdout}'
    return run.stdout


TALK = """ ✻ Claude Code

❯ 三项修复一起上线，上完把图片和视频各实测一遍

⏺ 分成四步，两步已经在做：

  - 取帧、确认卡：各派了一个会话，同时改
  - 部署：等这两步，准备好了会先问你
  - 实测：部署完再派，图片和视频分开测

❯ 旧分支也清一下，先列清单，别急着删

⏺ 记成另一条待办了，先派人列清单。删之前我把清单给你看，
  你点头才删。

────────────────────────────────────────────────────────
❯ """


# What was said before, (who, words, tools): None for who is a program typing.
SAID = [
    (26 * 3600, 'user', '标签名恢复后老是变回 zsh，先查一下是哪儿改的', 0),
    (26 * 3600 - 40, 'assistant', '我先看一下标签名从哪里来。', 3),
    (26 * 3600 - 300, 'assistant', '查到了：标签名每次恢复都重新取，取到的是进程名。已经派了一个会话去改，改完会重测。', 2),
    (5400, 'user', '三项修复一起上线，上完把图片和视频各实测一遍', 0),
    (5380, 'assistant', '先看三项修复各自在哪个分支。', 4),
    (5320, 'assistant', '都在测试分支上了，我来拆步骤。', 2),
    (5200, 'assistant', """拆成四步，两步已经在做：

- **取帧、确认卡**：各派了一个会话，同时改
- **部署**：等这两步，准备好了会先问你
- **实测**：部署完再派，图片和视频分开测""", 3),
    (4000, 'user', '[收件] 有 2 封新消息，来自打包机', 0),
    (3980, 'assistant', '打包机说旧包已经清掉，不用管。', 1),
    (2400, 'user', '<fibo from="p2" agent="Codex">取帧做完了，七次都对。</fibo>', 0),
    (2380, 'assistant', '记下了，取帧这步做完。', 1),
    (900, 'user', '现在三项各到哪了？', 0),
    (880, 'assistant', '我看一眼三个会话。', 3),
    (840, 'assistant', """三项里两项做完了，部署单还差一个人批准：

| 修复 | 到哪了 | 还差什么 |
|---|---|---|
| 取帧 | 做完了 | 无 |
| 确认卡 | 做完了 | 无 |
| 节点尺寸 | 做完了 | 竖拍没测到 |

部署单批下来我就派实测。用 `fibo step list` 也能看到每一步。""", 2),
]


ALLOW = 'git branch --merged main | xargs -n1 echo'
ASKS = f""" Bash command

   {ALLOW}
   List merged branches

 Do you want to proceed?
 ❯ 1. Yes
   2. Yes, and don't ask again for git branch commands
   3. No, and tell Claude what to do differently (esc)
"""


def talk_log(path, cwd, cid, now):
    """The same conversation as a log, as the CLI writes it."""
    lines, n = [], 0

    def add(kind, content, at, ends=False):
        nonlocal n
        n += 1
        stamp = time.strftime('%Y-%m-%dT%H:%M:%S.000Z', time.gmtime(at))
        lines.append({'type': kind, 'uuid': f'u{n}', 'sessionId': cid, 'cwd': str(cwd), 'timestamp': stamp,
                      'isSidechain': False, 'userType': 'external', 'entrypoint': 'cli',
                      'message': {'id': f'm{n}', 'role': kind, 'content': content, 'model': 'claude-opus-5-6',
                                  'stop_reason': 'end_turn' if ends else None}})
    for i, (ago, who, words, tools) in enumerate(SAID):
        at = now - ago
        if who == 'user':
            add('user', words, at)
            continue
        for k in range(tools):
            add('assistant', [{'type': 'tool_use', 'id': f't{n}', 'name': 'Bash', 'input': {'command': 'fibo step list'}}], at - 20 + k)
            add('user', [{'type': 'tool_result', 'tool_use_id': f't{n - 1}', 'content': 'ok'}], at - 19 + k)
        # The last thing said before the user's next words ends the turn.
        ends = i + 1 == len(SAID) or SAID[i + 1][1] == 'user'
        add('assistant', [{'type': 'text', 'text': words}], at, ends)
    state = os.environ['MOORING_FIXTURE_MANAGER']
    if state == 'limit':
        add('user', '旧分支也清一下，先列清单', now - 60)
        when = time.strftime('%-I:%M%p', time.localtime(now + 3 * 3600)).lower()
        add('assistant', [{'type': 'text', 'text': f"You've hit your session limit · resets {when}"}], now - 58)
        lines[-1]['isApiErrorMessage'] = True
    elif state == 'allow':
        add('user', '旧分支也清一下，先列清单', now - 60)
        add('assistant', [{'type': 'tool_use', 'id': 'ask', 'name': 'Bash', 'input': {'command': ALLOW}}], now - 50)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(''.join(json.dumps(line, ensure_ascii=False) + '\n' for line in lines))


# Writes down what is typed, as the CLI would, and answers it. `$1` is the log.
LISTENS = r"""
import json, os, sys, time, tty
log, cid = sys.argv[1], sys.argv[2]
tty.setraw(0)
sys.stdout.write('\x1b[?2004h'); sys.stdout.flush()
def say(kind, content):
    at = time.strftime('%Y-%m-%dT%H:%M:%S.000Z', time.gmtime())
    with open(log, 'a') as f:
        f.write(json.dumps({'type': kind, 'uuid': str(time.time_ns()), 'sessionId': cid, 'cwd': os.getcwd(), 'timestamp': at,
                            'isSidechain': False, 'userType': 'external', 'entrypoint': 'cli',
                            'message': {'id': str(time.time_ns()), 'role': kind, 'content': content, 'model': 'claude-opus-5-6',
                                        'stop_reason': 'end_turn' if kind == 'assistant' else None}}, ensure_ascii=False) + '\n')
held = b''
while True:
    got = os.read(0, 65536)
    if not got:
        break
    held += got
    if held.endswith(b'\r'):
        words = held[:-1].replace(b'\x1b[200~', b'').replace(b'\x1b[201~', b'').decode(errors='replace')
        held = b''
        sys.stdout.write('\r\n> ' + words.replace('\n', '\r\n  ') + '\r\n'); sys.stdout.flush()
        say('user', words)
        time.sleep(float(os.environ.get('FIXTURE_THINKS', '3')))
        say('assistant', [{'type': 'text', 'text': '记下了：' + words}])
"""


def fake_claude(root, home):
    """A `claude` for 总管's terminal: a recorded conversation, then it answers what is typed
    (or exits). On the login shell's PATH, which is the only one a terminal gets."""
    folder = root / 'fake-claude'; folder.mkdir(exist_ok=True)
    (folder / 'talk').write_text(TALK + ('\n' + ASKS if os.environ['MOORING_FIXTURE_MANAGER'] == 'allow' else ''))
    (folder / 'listens.py').write_text(LISTENS)
    ends = os.environ['MOORING_FIXTURE_MANAGER'] == 'ended'
    listens = shlex.join(['/usr/bin/python3', str(folder / 'listens.py'), str(home / TALK_LOG), TALK_ID])
    # The host knows an Agent by its program's name: this one is a shell called claude.
    (folder / 'as').mkdir(exist_ok=True)
    (folder / 'as/claude').symlink_to('/bin/sh')
    runs = shlex.join([str(folder / 'as/claude'), '-c', f'echo $$ > {folder}/pid; {listens}; :'])
    (folder / 'claude').write_text(f'#!/bin/sh\ncat {folder}/talk\n' + ('exit 1\n' if ends else f'{runs}\n'))
    (folder / 'claude').chmod(0o755)
    with (home / '.zprofile').open('a') as f:
        f.write(f'export PATH="$PATH:{folder}"\n')


TALK_ID = '7d0f8a52-1f0e-4c7e-9f59-0f5f4c1f3a10'
TALK_LOG = f'.claude/projects/manager/{TALK_ID}.jsonl'


def start_manager(root, home, rpc):
    """总管 started, and its terminal tied to that log as the CLI's own hook does."""
    r = rpc(root, {'StartManager': {'agent': 'Claude', 'terminal': 'manager'}})
    assert 'Error' not in r, r
    t = next(t for t in rpc(root, 'Workspace')['Workspace']['terminals'] if t['id'] == 'manager')
    log = home / TALK_LOG
    talk_log(log, t['cwd'], TALK_ID, int(time.time()))
    if os.environ['MOORING_FIXTURE_MANAGER'] == 'ended':
        return
    pid, deadline = root / 'fake-claude/pid', time.monotonic() + 15
    while not pid.is_file() or not pid.read_text().strip():
        assert time.monotonic() < deadline, 'the fake claude never started'
        time.sleep(.1)
    hook = {'runtime': 'Claude', 'pid': int(pid.read_text()), 'cli_session_id': TALK_ID, 'transcript': str(log), 'ended': False, 'event': None}
    r = rpc(root, {'Hook': hook})
    assert 'Error' not in r, r
    if os.environ['MOORING_FIXTURE_MANAGER'] == 'allow':
        r = rpc(root, {'Hook': {**hook, 'event': 'PermissionRequest'}})
        assert 'Error' not in r, r
    time.sleep(1.5)


def prepare(binary, root, edit):
    todos = SMALL + (MANY if os.environ['MOORING_FIXTURE_STEPS'] == 'many' else [])
    # All of them first: a step may wait for one in another todo.
    for n, (title, space, _) in enumerate(todos):
        edit(root, {'AddTask': {'id': f'steps{n}', 'space': space, 'title': title, 'description': '', 'acceptance': [], 'agent': 'Claude'}})
    for title, _, steps in todos:
        for step in steps:
            name, *flags = (step,) if isinstance(step, str) else step
            fibo(binary, root, 'step', 'set', name, '--task', title, *flags)
    fibo(binary, root, 'todo', 'note', '--done', '--task', '项目说明补上安装步骤', '三个系统的安装步骤都补上了，新机器照着装通了。Windows 7 没试。')
    fibo(binary, root, 'todo', 'note', '--task', '三项修复一起上线', '九个会话都在等这张部署单，只让一个盯着。')
    print(fibo(binary, root, 'step', 'list'))
