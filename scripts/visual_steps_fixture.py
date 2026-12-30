"""Todos cut into steps for visual-fixture.py (MOORING_FIXTURE_STEPS), written the way a
conversation writes them: with the `fibo step` command, against the fixture's own host."""
import os, subprocess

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
        ('问几句实测', '--after', '部署第二单', '--ask', '问三句要花最多 30 积分，准不准？'),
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


def fake_claude(root, home):
    """A `claude` for 总管's terminal: a recorded conversation, then it waits (or exits). On the
    login shell's PATH, which is the only one a terminal gets."""
    folder = root / 'fake-claude'; folder.mkdir(exist_ok=True)
    (folder / 'talk').write_text(TALK)
    ends = os.environ['MOORING_FIXTURE_MANAGER'] == 'ended'
    (folder / 'claude').write_text(f'#!/bin/sh\ncat {folder}/talk\n' + ('exit 1\n' if ends else 'exec cat >/dev/null\n'))
    (folder / 'claude').chmod(0o755)
    # Who takes over from it, on ManagerTaking.
    (folder / 'codex').write_text('#!/bin/sh\nprintf "%s\\n" "" "› 收到交接单" "" "• 先不动手，把手上的 5 件核对一遍" ""\nexec cat >/dev/null\n')
    (folder / 'codex').chmod(0o755)
    with (home / '.zprofile').open('a') as f:
        f.write(f'export PATH="$PATH:{folder}"\n')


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
