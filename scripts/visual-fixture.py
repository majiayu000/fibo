#!/usr/bin/env python3
"""A workbench full of sample sessions, for screenshots that need real-looking data.

Private HOME and runtime, synthetic Codex logs (40 sessions over 5 spaces, with tests,
patches, questions and finished turns), three todos, a split tab. No model calls,
credentials or user data. Needs a debug build with visual tests:
`cargo build -p fibo-host -p fibo-app --features fibo-app/visual-test`.

  python3 scripts/visual-fixture.py prepare          # start an isolated host and seed it
  python3 scripts/visual-fixture.py capture DIR      # render MOORING_PAGE_LIST into DIR
  python3 scripts/visual-fixture.py stop

Pages are the harness's names, e.g. MOORING_PAGE_LIST=Dense-first-standard-light,Main.
MOORING_VISUAL_BIN picks the build directory (default target/debug).
MOORING_PAGE_LIST=KeyboardWalk at prepare and capture adds a local plugin and a Tab byte probe.
CompleteHistory leaves the finished Codex conversation in p1 above a running zsh.
MOORING_FIXTURE_BOARD=1 at prepare fills the board's worst cases: a live running turn, three
done sessions, and a long branch on every project.
MOORING_FIXTURE_QUOTA_SPARE=1 at prepare has the week's usage window renew in five hours, for
StatusQuota.
MOORING_FIXTURE_QUOTA_NAMED=1 at prepare adds a plugin giving Codex one model's week beside the
account's, for StatusQuota; =near has it at 91%, so the bar shows it too.
MOORING_FIXTURE_QUOTA_PIN at prepare pins the given Agent key for StatusQuota.
MOORING_FIXTURE_CONTEXT=1 at prepare states how full each session's context window is.
MOORING_FIXTURE_IMAGE_PROMPT=1 shows a shared-daemon Codex pane whose first message
contains a large pasted image. The terminal must bind from the prompt alone.
With MOORING_FIXTURE_CODEX_LIMIT=1 its turn then stops on the usage limit (出错了).
With MOORING_FIXTURE_CODEX_LIMIT=report the program also reports the error over OSC 7501.
MOORING_WHY_EVIDENCE=1 at capture opens that pane's menu (1-menu.png) and its explanation.
MOORING_LANG=en (or zh) at capture renders the window in that language; Settings-<Page> pages
(Settings-General, Settings-Look, …) open the settings window.
MOORING_FIXTURE_MACHINES=1 at prepare lists two other computers that never connect, for
Settings-Phones.
MOORING_SETTINGS_QUERY at capture types into the settings search, for a card below the fold.
MOORING_FIXTURE_EMPTY=1 at prepare makes one space with no sessions, for Main or EmptyTab.
MOORING_FIXTURE_EXITED_TERMINAL=1 at prepare keeps an exited shell's tab across a host
handoff, for Main.
MOORING_FIXTURE_PREVIEW=1 shows a finished Codex turn with a real local HTTP server
on an ephemeral port, for Main and PaneMenu on macOS.
MOORING_FIXTURE_FRESH=1 with MOORING_FIXTURE_BOARD adds a Codex just opened, not spoken to yet.
MOORING_FIXTURE_UNLINKED=1 at prepare adds a tab of Agents no conversation is tied to, for the
SidebarUnlinked-* pages.
MOORING_FIXTURE_PR=1 at prepare turns on 查 PR 和 CI 状态 and puts a `gh` first on the host's
PATH that answers from recorded output by project: passed, failed, running, a draft, none.
Use =matrix with MOORING_FIXTURE_BOARD to put the three Needs cards on different projects,
or =off to install the same recorder with the setting off. =fix puts an asking and a finished
session on the project whose checks failed: CiFixBlocked, CiFixDrawer, CiFixPreview and CiFixSend
show 让它修 there, and Main after them what the finished one's terminal got.
MOORING_FIXTURE_STEPS=1 (with MOORING_FIXTURE_BOARD, for its running turn) cuts todos into
steps with `fibo step`, for Manager and ManagerStep; =many adds enough to fold some.
MOORING_FIXTURE_MANAGER=1 with it has 总管 started, by a `claude` that prints a recorded
conversation; without it Manager shows how one is started. =ended has that `claude` exit.
MOORING_FIXTURE_WORKTREES=1 gives the first two sessions long, nearly identical branches
in linked worktrees. The third stays on the space's own branch.
"""
import json, os, pathlib, shlex, socket, struct, subprocess, sys, tempfile, time

BASE = pathlib.Path(__file__).resolve().parents[1]
STATE = pathlib.Path.home() / 'Library/Caches/MooringVisual/state.json'
BIN = pathlib.Path(os.environ.get('MOORING_VISUAL_BIN', BASE / 'target/debug'))


def read(s, n):
    b = b''
    while len(b) < n:
        chunk = s.recv(n - len(b))
        assert chunk, 'host closed the connection'
        b += chunk
    return b


def send(s, obj):
    b = b'\1' + json.dumps(obj).encode()
    s.sendall(struct.pack('>I', len(b)) + b)


def receive(s):
    return json.loads(read(s, struct.unpack('>I', read(s, 4))[0])[1:])


def rpc(root, obj):
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(10)
        s.connect(str(pathlib.Path(root) / 'runtime/workbench.sock'))
        send(s, {'Hello': {'major': 3}})
        receive(s)
        send(s, obj)
        return receive(s)


def edit(root, obj):
    r = rpc(root, {'Edit': {'edit': obj}})
    assert 'Error' not in r, r
    return r


names = ['工作空间', 'sys', '模型上线 work', 'mooring', 'codex-mall']
LONG_TITLES = {12: 'Opus 5.5 dev环境 run_8746132f59319f2d27c0a1b2c3d4e5f6a7b8c9d0', 14: '文档里还有这些内容： - 产品为什么可能这么理解： 官网和定价页写的是另一回事，需要逐条核对后再回复'}
titles = ['修标签命名', '查 tab_name 从哪来', '核对标签测试', '审查反馈接口改动', '实现缓存结果补传', '核查指纹变更', '评估视频队列方案', '整理项目说明']
TASKS = [
    ('标签命名依旧有问题', '新开的终端标签还是叫 zsh。启动 Agent 时应该用待办标题命名标签；Agent 退出后保留这个名字，不要退回进程名。',
     ['新开 Codex 标签显示待办标题，不是 zsh', 'Agent 退出后标签名保留', 'cargo test -p fibo-app 全部通过']),
    ('健身', '', []),
    ('睡觉', '', []),
]


def session_worktrees(root):
    repo = root / 'projects' / names[0]
    repo.mkdir(parents=True, exist_ok=True)
    def git(*args):
        subprocess.run(['git', '-C', str(repo), '-c', 'user.name=Fixture',
                        '-c', 'user.email=fixture@example.invalid', *args], check=True)
    git('init', '-q', '-b', 'main')
    git('commit', '--no-gpg-sign', '--allow-empty', '-qm', 'first')
    paths = {}
    for i, suffix in enumerate(['', '-2']):
        name = 'consolidate-local-sessions' + suffix
        paths[i] = root / 'project.worktrees' / name
        git('worktree', 'add', '-q', '-b', 'fibo/' + name, str(paths[i]), 'HEAD')
    return paths


def fake_gh(root, home, names):
    """A `gh` that prints a recorded `gh pr view --json` by project, with the setting on."""
    config = home / '.config/fibo'; config.mkdir(parents=True, exist_ok=True)
    enabled = os.environ.get('MOORING_FIXTURE_PR') != 'off'
    (config / 'pr-status').write_text('on\n' if enabled else 'off\n')
    run = lambda status, conclusion, name='fmt': {'__typename': 'CheckRun', 'status': status, 'conclusion': conclusion, 'workflowName': 'CI', 'name': name,
                                                   'detailsUrl': 'https://github.com/example/fixture/actions/runs/77/job/8'}
    answers = [(602, 'OPEN', False, [run('COMPLETED', 'SUCCESS')] * 3),
               (611, 'OPEN', False, [run('COMPLETED', 'SUCCESS'), run('COMPLETED', 'FAILURE', 'Workbench Rust checks'), run('COMPLETED', 'FAILURE', 'Shared crates on Linux')]),
               (640, 'OPEN', False, [run('COMPLETED', 'SUCCESS'), run('IN_PROGRESS', '')]),
               (655, 'OPEN', True, [])]
    lines = ['#!/bin/sh', '''printf '%s|%s|%s|%s|%s|%s\\n' "$PWD" "$#" "$@" >> "$0.calls"''',
             'case "$(basename "$PWD")" in']
    for name, (number, state, draft, checks) in zip(names, answers):
        out = json.dumps({'number': number, 'url': f'https://github.com/example/fixture/pull/{number}', 'state': state, 'isDraft': draft, 'reviewDecision': '', 'statusCheckRollup': checks})
        lines.append(f'  {shlex.quote(name)}) printf %s {shlex.quote(out)} ;;')
    lines += ['  *) echo "no pull requests found" >&2; exit 1 ;;', 'esac']
    bin_dir = root / 'fake-gh'; bin_dir.mkdir(exist_ok=True)
    (bin_dir / 'gh.calls').write_text('')
    (bin_dir / 'gh').write_text('\n'.join(lines) + '\n'); (bin_dir / 'gh').chmod(0o755)
    return str(bin_dir)


def call(cid, n, cmd, output, at):
    args = {'cmd': cmd} if cmd else {'input': output[1]}
    return [(at, 'response_item', {'type': 'function_call', 'name': 'exec_command' if cmd else 'apply_patch', 'call_id': f'{cid}-{n}', 'arguments': json.dumps(args)}),
            (at, 'response_item', {'type': 'function_call_output', 'call_id': f'{cid}-{n}', 'output': output if cmd else output[0]})]


def patch(path):
    body = ''.join(f'+line {n}\n' for n in range(12)) + '-old\n-older\n'
    return ('Success. Updated the following files:\nM ' + path, f'*** Begin Patch\n*** Update File: {path}\n@@\n{body}*** End Patch')


def preview(root, project, logs, deadline):
    """Use a real listener and the CLI footer so both builds judge the same evidence."""
    (root / 'codex').symlink_to('/bin/sh')
    output, ready = root / 'banner', root / 'ready'
    command = f'{shlex.quote(sys.executable)} -u -m http.server 0 --bind 127.0.0.1'
    script = (f'CODEX_THREAD_ID=visual-0 {command} >{shlex.quote(str(output))} </dev/null & '
              f'while [ ! -e {shlex.quote(str(ready))} ]; do sleep 0.1; done; '
              'cat reply; printf "\\n1 background terminal running · /ps to view · /stop to close\\n"; read -r line')
    launch = {'id': 'p0', 'space': 's0', 'argv': [str(root / 'codex'), '-c', script],
              'cwd': str(project), 'cols': 100, 'rows': 30}
    assert 'Error' not in rpc(root, {'Launch': launch})
    edit(root, {'CreateTab': {'tab': {'id': 'feedback', 'space': 's0', 'title': '网页预览',
                                     'default_task': None, 'layout': {'Leaf': 'p0'}}}})
    while not output.exists() or ' port ' not in output.read_text():
        assert time.monotonic() < deadline, 'no listener'
        time.sleep(.05)
    port = int(output.read_text().split(' port ')[1].split()[0])
    reply = f'网页已生成，预览地址为 http://127.0.0.1:{port}/'
    (project / 'reply').write_text(reply + '\n')
    log = logs / 'visual-0.jsonl'
    now = int(time.time())
    rows = [(now - 10, 'session_meta', {'id': 'visual-0', 'cwd': str(project), 'source': 'cli'}),
            (now - 9, 'event_msg', {'type': 'task_started', 'turn_id': 't1'}),
            (now - 8, 'event_msg', {'type': 'user_message', 'message': '打开网页预览'}),
            *call('visual-0', 1, command, 'running', now - 5),
            (now, 'event_msg', {'type': 'task_complete', 'last_agent_message': reply})]
    log.write_text(''.join(json.dumps({'timestamp': at, 'type': t, 'payload': p}) + '\n' for at, t, p in rows))
    pid = rpc(root, 'Workspace')['Workspace']['terminals'][0]['pid']
    assert 'Error' not in rpc(root, {'Hook': {'runtime': 'Codex', 'pid': pid, 'cli_session_id': 'visual-0',
                                              'transcript': str(log), 'ended': False, 'event': None}})
    ready.touch()
    while True:
        content = rpc(root, 'Workspace')['Workspace']['content']
        if any(s['id'].isdigit() for c in content.values() for s in c.get('shells', [])):
            break
        assert time.monotonic() < deadline, 'no preview process matched'
        time.sleep(.1)


if sys.argv[1] == 'prepare':
    parent = STATE.parent; parent.mkdir(parents=True, exist_ok=True)
    root = pathlib.Path(tempfile.mkdtemp(prefix='todo-', dir=parent)); home = pathlib.Path(tempfile.mkdtemp(prefix='kltodo-home-', dir='/tmp'))
    logs = home / '.codex/sessions'; logs.mkdir(parents=True); (home / '.claude/projects').mkdir(parents=True)
    keyboard_walk = 'KeyboardWalk' in os.environ.get('MOORING_PAGE_LIST', '').split(',')
    if keyboard_walk:
        plugin = home / '.config/fibo/plugins/keyboard-fixture'
        plugin.mkdir(parents=True)
        (plugin / 'plugin.json').write_text(json.dumps({
            'api': 1, 'id': 'keyboard-fixture', 'name': 'Keyboard fixture', 'version': '1.0.0',
            'provides': ['actions'], 'mooring': 3, 'network': False,
            'options': [{'key': 'enabled', 'title': 'Fixture option', 'type': 'boolean', 'default': False}],
        }))
        (plugin / 'actions.json').write_text(json.dumps({
            'api': 1, 'actions': [{'id': 'keyboard-action', 'title': 'Fixture action',
                                  'command': 'echo fixture', 'run': 'paste'}],
        }))
    if pin := os.environ.get('MOORING_FIXTURE_QUOTA_PIN'):
        config = home / '.config/fibo'
        config.mkdir(parents=True)
        (config / 'quota-pin').write_text(pin + '\n')
    if os.environ.get('MOORING_FIXTURE_MACHINES'):  # 其他电脑 that never connect, for Settings-Phones
        config = home / '.config/fibo'; config.mkdir(parents=True, exist_ok=True)
        (config / 'machines.json').write_text('[{"host": "agentos.invalid", "auto": true}, {"host": "mini.invalid"}]')
    exited_terminal = os.environ.get('MOORING_FIXTURE_EXITED_TERMINAL')
    with_preview = os.environ.get('MOORING_FIXTURE_PREVIEW')
    if os.environ.get('MOORING_FIXTURE_EMPTY') or exited_terminal or with_preview:
        name = '网页预览' if with_preview else 'Resize regression'
        project = root / 'projects' / name; project.mkdir(parents=True)
        env = {'PATH': '/usr/bin:/bin:/usr/sbin:/sbin', 'HOME': str(home), 'CODEX_HOME': str(home / '.codex'), 'CLAUDE_CONFIG_DIR': str(home / '.claude'), 'LANG': 'en_US.UTF-8'}
        if with_preview: env['MOORING_CLI_PROCESS'] = 'bash'  # /bin/sh on macOS
        host = subprocess.Popen([str(BIN / 'fibo'), 'serve', '--runtime', str(root / 'runtime')], env=env, stdout=subprocess.DEVNULL, stderr=open(root / 'host.log', 'w'), start_new_session=True)
        STATE.write_text(json.dumps({'root': str(root), 'home': str(home), 'host': host.pid}))
        deadline = time.monotonic() + 30
        while not (root / 'runtime/workbench.sock').exists():
            assert host.poll() is None and time.monotonic() < deadline; time.sleep(.05)
        edit(root, {'AddSpace': {'id': 's0', 'name': name, 'cwd': str(project)}})
        if with_preview: preview(root, project, logs, deadline)
        if exited_terminal:
            launch = {'id': 'exited', 'space': 's0', 'argv': ['/bin/sh', '-c', 'exit 0'],
                      'cwd': str(project), 'cols': 80, 'rows': 24}
            assert 'Error' not in rpc(root, {'Launch': launch})
            edit(root, {'CreateTab': {'tab': {'id': 'feedback', 'space': 's0', 'title': 'zsh 2',
                                             'default_task': None, 'layout': {'Leaf': 'exited'}}}})
            while True:
                terminals = rpc(root, 'Workspace')['Workspace']['terminals']
                if any(t['id'] == 'exited' and t['state'] == 'Exited' for t in terminals):
                    break
                assert time.monotonic() < deadline, 'shell did not exit'
                time.sleep(.05)
            request = {'Attach': {'id': 'exited', 'takeover': False, 'watch': True}}
            assert 'Attached' in rpc(root, request), 'first host lost the last screen'
            newer = subprocess.Popen([str(BIN / 'fibo'), 'serve', '--runtime',
                                      str(root / 'runtime'), '--takeover'], env=env,
                                     stdout=subprocess.DEVNULL, stderr=open(root / 'host.log', 'a'),
                                     start_new_session=True)
            STATE.write_text(json.dumps({'root': str(root), 'home': str(home), 'host': newer.pid}))
            assert host.wait(timeout=20) == 0, 'old host did not hand off'
            host = newer
            while True:
                try:
                    assert 'Error' in rpc(root, request), 'new host attached an exited terminal'
                    break
                except (ConnectionRefusedError, FileNotFoundError):
                    assert host.poll() is None and time.monotonic() < deadline
                    time.sleep(.05)
        state = {'root': str(root), 'home': str(home), 'host': host.pid}
        STATE.write_text(json.dumps(state)); print(state)
        sys.exit(0)
    named = os.environ.get('MOORING_FIXTURE_QUOTA_NAMED')
    if named:
        # What claude-quota's /usage source gives, from a plugin of its own: Codex is what has
        # sessions here. The reading is kept beside the newer one its logs give.
        plugin = home / '.config/fibo/plugins/fixture-quota'; plugin.mkdir(parents=True)
        (plugin / 'plugin.json').write_text(json.dumps({'api': 1, 'id': 'fixture-quota', 'name': 'fixture', 'provides': ['quota'], 'mooring': 8}))
        (plugin / 'quota.json').write_text(json.dumps({'api': 1, 'sources': [{'agent': 'codex', 'file': 'named.json', 'at': '/at', 'windows': [
            {'minutes': 10080, 'name': '/name', 'used': '/used', 'resets_at': '/resets_at'}]}]}))
        data = home / '.config/fibo/plugin-data/fixture-quota'; data.mkdir(parents=True)
        at = int(time.time())
        (data / 'named.json').write_text(json.dumps({'at': at - 800, 'name': 'Fable', 'used': 91 if named == 'near' else 12, 'resets_at': at + 5 * 86400}))
    now = int(time.time())
    if os.environ.get('MOORING_FIXTURE_CLAUDE_QUOTA'):
        import visual_quota_fixture
        visual_quota_fixture.prepare(home, BIN, now, os.environ['MOORING_FIXTURE_CLAUDE_QUOTA'])
    # MOORING_FIXTURE_CODEX_CHILDREN=quota exercises the real log parser and status popover.
    pace = os.environ.get('MOORING_FIXTURE_CODEX_CHILDREN') == 'quota'
    if pace:
        LONG_TITLES[1] = '定位侧栏里长标题挤占按钮空间的原因，保留右侧的用量数字和主对话入口'
    def measure(records, at, used, tokens):
        records[0][2]['creator_account_id'] = 'fixture-account'
        records.append((at, 'event_msg', {'type': 'token_count',
            'info': {'total_token_usage': {'total_tokens': tokens + 9000},
                     'last_token_usage': {'input_tokens': 9000, 'cached_input_tokens': 9000, 'output_tokens': tokens}},
            'rate_limits': {'limit_id': 'codex',
                            'primary': {'used_percent': 42, 'window_minutes': 300, 'resets_at': now + 7200},
                            'secondary': {'used_percent': used, 'window_minutes': 10080, 'resets_at': now + 4 * 86400}}}))

    image_prompt = os.environ.get('MOORING_FIXTURE_IMAGE_PROMPT')
    worktrees = session_worktrees(root) if os.environ.get('MOORING_FIXTURE_WORKTREES') else {}
    session_dirs = ({i: root / 'projects' / names[i + 1] for i in range(3)}
                    if os.environ.get('MOORING_FIXTURE_PR') == 'matrix' else
                    {0: root / 'projects' / names[1], 1: root / 'projects' / names[1]}
                    if os.environ.get('MOORING_FIXTURE_PR') == 'fix' else worktrees)
    for n in range(0 if image_prompt else 40):
        project = session_dirs.get(n, root / 'projects' / names[n // 8]); project.mkdir(parents=True, exist_ok=True)
        stamp = now - (6 * 86400 if n % 8 == 5 else 60 * (n + 1)); cid = f'visual-{n}'
        records = [(stamp - 3600, 'session_meta', {'id': cid, 'cwd': str(project), 'source': 'cli', 'originator': 'codex-tui', 'thread_source': 'user'}),
                   (stamp - 3600, 'event_msg', {'type': 'user_message', 'message': (LONG_TITLES.get(n) if os.environ.get('MOORING_FIXTURE_BOARD') else None) or titles[n % 8] + ('' if n < 8 else ' · ' + names[n // 8])}),
                   (stamp - 3600, 'event_msg', {'type': 'task_started', 'turn_id': cid + '-turn'})]
        if n == 0:
            records += call(cid, 1, None, patch('crates/fibo-app/src/workbench/tabs.rs'), stamp - 1500)
            records += call(cid, 2, 'cargo test -p fibo-app tab_title', 'Process exited with code 0\ntest result: ok. 4 passed; 0 failed', stamp - 1260)
            records += call(cid, 3, 'cargo test -p fibo-app', 'Process exited with code 101\ntest result: FAILED. 211 passed; 2 failed', stamp - 720)
            # The account's usage windows, so the status bar has a quota cell to draw.
            records.append((stamp - 700, 'event_msg', {'type': 'token_count', 'rate_limits': {
                'primary': {'used_percent': 42.0, 'window_minutes': 300, 'resets_at': now + 7200},
                'secondary': {'used_percent': 31.0, 'window_minutes': 10080, 'resets_at': now + (5 * 3600 if os.environ.get('MOORING_FIXTURE_QUOTA_SPARE') else 4 * 86400)}}}))
        if os.environ.get('MOORING_FIXTURE_CONTEXT'):
            # How full each session's context is: under the line, past it, and close to the end.
            records.append((stamp - 600, 'event_msg', {'type': 'token_count', 'info': {
                'model_context_window': 475000,
                'last_token_usage': {'input_tokens': [399000, 290000, 180000][n % 3]}}}))
        if n == 1:
            records += call(cid, 1, None, patch('crates/fibo-core/src/model.rs'), stamp - 400)
            records += call(cid, 2, 'cargo test -p fibo-app tab_title_survives_exit', 'Process exited with code 0\ntest result: ok. 1 passed; 0 failed', stamp - 300)
            records += call(cid, 3, 'cargo test -p fibo-app', 'Process exited with code 0\ntest result: ok. 213 passed; 0 failed', stamp - 200)
        if n == 4 and os.environ.get('MOORING_FIXTURE_BOARD'):
            # The live running turn has changed a file: 在跑's card and row say so (#516).
            records += call(cid, 1, None, patch('crates/fibo-app/src/workbench/board/card.rs'), stamp - 300)
        if n == 1 and os.environ.get('MOORING_SEARCH_QUERY') == '#636':
            # One original reply before 200 newer matches. The original's ending is
            # outside the excerpt, so opening the result has to read the saved record.
            original = '原始评审 #636\n' + '请核对画布入口和迁移。\n' * 32 + '原消息最后一行：保留写入方。'
            records.append((stamp - 250, 'event_msg', {'type':'agent_message', 'message':original}))
            for i in range(200):
                records.append((stamp - 249, 'event_msg', {'type':'user_message', 'message': f'后续消息 #636 第 {i + 1} 条'}))
        if pace and n < 3:
            measure(records, stamp - 90, 31 if n != 2 else 25, [200, 130, 70][n])
        group = n % 8
        if group == 0: records.append((stamp, 'event_msg', {'type': 'request_user_input', 'message': '标签名在退出后要不要保留？我倾向保留，等你确认。', 'questions': [{'question': '标签名在退出后要不要保留？', 'options': [{'label': '保留，下次打开还叫这个名字'}, {'label': '不保留，按目录重新起名'}]}]}))
        elif group == 1: records.append((stamp, 'event_msg', {'type': 'task_complete', 'last_agent_message': '已找到 tab_name 的来源。'}))
        elif group == 2: records.extend([(stamp, 'response_item', {'type': 'function_call', 'name': 'exec_command', 'call_id': 'test', 'arguments': json.dumps({'cmd': 'bun test'})}), (stamp, 'response_item', {'type': 'function_call_output', 'call_id': 'test', 'output': 'Process exited with code 0\n31 pass 0 fail'}), (stamp, 'event_msg', {'type': 'task_complete', 'last_agent_message': '已完成，请核对。'})])
        elif group != 4: records.append((stamp, 'event_msg', {'type': 'turn_aborted'}))
        (logs / (cid + '.jsonl')).write_text(''.join(json.dumps({'timestamp': at, 'type': t, 'payload': p}, ensure_ascii=False) + '\n' for at, t, p in records))
        if os.environ.get('MOORING_FIXTURE_UNLINKED'): os.utime(logs / (cid + '.jsonl'), (stamp, stamp))
    if os.environ.get('MOORING_FIXTURE_CODEX_CHILDREN'):
        # Real child logs, parsed by the host in both builds; no UI-injected list.
        parent = logs / 'visual-0.jsonl'
        with parent.open('a') as f:
            f.write(json.dumps({'timestamp': now - 200, 'type': 'event_msg', 'payload': {'type': 'task_started', 'turn_id': 'children'}}) + '\n')
        for n, (name, end) in enumerate([('review_small_prs', None), ('loom_ci', 'task_complete'), ('rui_quota_acceptance', 'turn_aborted')]):
            cid = f'visual-child-{n}'
            spawn = {'parent_thread_id': 'visual-0', 'depth': 1, 'agent_path': '/root/' + name}
            records = [(now - 180 + n * 10, 'session_meta', {'id': cid, 'cwd': str(root / 'projects/工作空间'), 'source': {'subagent': {'thread_spawn': spawn}}, 'agent_nickname': name}),
                       (now - 180 + n * 10, 'event_msg', {'type': 'task_started', 'turn_id': cid})]
            if pace: measure(records, now - 140 + n, 31, 200)
            if end: records.append((now - 50 + n * 10, 'event_msg', {'type': end}))
            (logs / (cid + '.jsonl')).write_text(''.join(json.dumps({'timestamp': at, 'type': kind, 'payload': payload}) + '\n' for at, kind, payload in records))
    child_sources = None
    if os.environ.get('MOORING_FIXTURE_CHILD_ADAPTERS'):
        import visual_child_fixture
        child_sources = (visual_child_fixture.prepare_workflows(root, home, now)
                         if os.environ['MOORING_FIXTURE_CHILD_ADAPTERS'] == 'workflows'
                         else visual_child_fixture.prepare_names(root, home, now)
                         if os.environ['MOORING_FIXTURE_CHILD_ADAPTERS'] == 'names'
                         else visual_child_fixture.prepare_kimi_gemini(root, home, now)
                         if os.environ['MOORING_FIXTURE_CHILD_ADAPTERS'] == 'kimi-gemini'
                         else visual_child_fixture.prepare_more(root, home, now)
                         if os.environ['MOORING_FIXTURE_CHILD_ADAPTERS'] == 'more'
                         else visual_child_fixture.prepare(root, home, BIN, now))
    env = {'PATH': '/usr/bin:/bin:/usr/sbin:/sbin', 'HOME': str(home), 'CODEX_HOME': str(home / '.codex'), 'CLAUDE_CONFIG_DIR': str(home / '.claude'), 'LANG': 'en_US.UTF-8'}
    if os.environ.get('MOORING_FIXTURE_PR'): env['PATH'] = fake_gh(root, home, names) + ':' + env['PATH']
    if os.environ.get('MOORING_FIXTURE_MANAGER'):
        import visual_steps_fixture
        visual_steps_fixture.fake_claude(root, home)
    host = subprocess.Popen([str(BIN / 'fibo'), 'serve', '--runtime', str(root / 'runtime')], env=env, stdout=subprocess.DEVNULL, stderr=open(root / 'host.log', 'w'), start_new_session=True)
    STATE.write_text(json.dumps({'root': str(root), 'home': str(home), 'host': host.pid}))
    deadline = time.monotonic() + 30
    while not (root / 'runtime/workbench.sock').exists():
        assert host.poll() is None and time.monotonic() < deadline; time.sleep(.05)
    if image_prompt:
        project = root / 'projects' / '图片提问'
        project.mkdir(parents=True)
        edit(root, {'AddSpace': {'id': 's0', 'name': '图片提问', 'cwd': str(project)}})
        (root / 'codex').symlink_to('/bin/sh')
        prompt = '看一下 [Image #1] 这个窗格为什么没有完成按钮？'
        script = f'printf "› %s\\n\\n• 正在检查窗格状态。\\n" {shlex.quote(prompt)}; read -r line'
        if os.environ.get('MOORING_FIXTURE_CODEX_LIMIT') == 'report':
            script = r"printf '\033]7501;state=error\007'; " + script
        launch = {'id': 'p0', 'space': 's0', 'argv': [str(root / 'codex'), '-c', script],
                  'cwd': str(project), 'cols': 100, 'rows': 30}
        assert 'Error' not in rpc(root, {'Launch': launch})
        edit(root, {'CreateTab': {'tab': {'id': 'feedback', 'space': 's0', 'title': 'Codex',
                                         'default_task': None, 'layout': {'Leaf': 'p0'}}}})
        # A separate writer, no Hook, log descriptor or command-line conversation id.
        # An older log or one created in the same second cannot identify a new pane.
        time.sleep(1.2)
        now = int(time.time())
        rows = [('session_meta', {'id': 'visual-image', 'cwd': str(project), 'source': 'vscode',
                                  'originator': 'codex-tui', 'thread_source': 'user'}),
                ('event_msg', {'type': 'task_started', 'turn_id': 't1'}),
                ('response_item', {'type': 'message', 'role': 'developer', 'content': [
                    {'type': 'input_text', 'text': 'x' * (133 * 1024)}]}),
                ('response_item', {'type': 'message', 'role': 'user', 'content': [
                    {'type': 'input_text', 'text': '<image name=[Image #1] path="/tmp/test.png">'},
                    {'type': 'input_image', 'image_url': 'data:image/png;base64,' + 'A' * 1072000},
                    {'type': 'input_text', 'text': '</image>'}, {'type': 'input_text', 'text': prompt}]}),
                ('response_item', {'type': 'message', 'role': 'assistant', 'content': [
                    {'type': 'output_text', 'text': '正在检查窗格状态。'}]})]
        if os.environ.get('MOORING_FIXTURE_CODEX_LIMIT'):
            # New Codex ends a failed turn with task_complete and the reason beside it.
            limit = ('You’ve hit your usage limit. Visit https://chatgpt.com/settings/usage to purchase '
                     'more credits or try again at Dec 22nd, 2026 7:04 AM.')
            rows.append(('event_msg', {'type': 'task_complete', 'turn_id': 't1', 'last_agent_message': None,
                                       'error': {'message': limit, 'codex_error_info': 'usage_limit_exceeded'}}))
        data = ''.join(json.dumps({'timestamp': now, 'type': t, 'payload': p}) + '\n' for t, p in rows)
        (root / 'turn').write_text(data)
        (root / 'turn').rename(logs / 'visual-image.jsonl')
        while not rpc(root, 'Workspace')['Workspace']['agent_sessions']:
            assert time.monotonic() < deadline, 'image prompt missing from index'
            time.sleep(.1)
        sys.exit(0)
    for n, name in enumerate(names): edit(root, {'AddSpace': {'id': f's{n}', 'name': name, 'cwd': str(root / 'projects' / name)}})
    # A space whose folder is gone, as after deleting a worktree.
    edit(root, {'AddSpace': {'id': 's5', 'name': '新空间', 'cwd': str(root / 'projects/gone')}})
    for n, (title, description, criteria) in enumerate(TASKS):
        edit(root, {'AddTask': {'id': f'task{n}', 'space': 's0', 'title': title, 'description': description, 'acceptance': [{'id': f't{n}-c{i}', 'description': text, 'evidence': []} for i, text in enumerate(criteria)], 'agent': 'Codex'}})
    if os.environ.get('MOORING_FIXTURE_TODO_CLOSE'):
        # An Agent said 睡觉 is done; 健身 you already completed.
        edit(root, {'AddTaskNote': {'task': 'task2', 'session': None, 'text': 'PR #12 已合并，CI 全绿。', 'done': True}})
        edit(root, {'SetTaskOutcome': {'id': 'task1', 'outcome': 'Completed'}})
    (root / 'codex').symlink_to('/bin/sh')
    history = 'CompleteHistory' in os.environ.get('MOORING_PAGE_LIST', '')
    for n in range(3):
        lines = ['› ' + titles[n], '', '• 已读取项目上下文', '• 修改标签命名', '', '此处为隔离视觉测试输出，未调用模型。']
        script = 'exec 3<' + shlex.quote(str(logs / f'visual-{n}.jsonl')) + '; printf "%s\\n" ' + ' '.join(shlex.quote(s) for s in lines) + '; while IFS= read -r line; do printf "%s\\n" "$line"; done'
        if keyboard_walk and n == 0:
            script = 'stty raw -echo; dd bs=1 count=1 of="$HOME/fixture-tab"; stty sane; ' + script
        if os.environ.get('MOORING_FIXTURE_PR'):
            # As the CLIs do: a pasted message may span lines.
            script = r"printf '\033[?2004h'; " + script
        argv = ['/bin/zsh', '-f'] if history and n == 1 else [str(root / 'codex'), '-c', script]
        r = rpc(root, {'Launch': {'id': f'p{n}', 'space': 's0', 'argv': argv, 'cwd': str(root / 'projects/工作空间'), 'cols': 90, 'rows': 35}}); assert 'Error' not in r, r
    if child_sources:
        visual_child_fixture.launch(root, child_sources, rpc)
    start = ['/bin/zsh', '-f']
    if os.environ.get('MOORING_FIXTURE_UNBOUND_AGENT'):
        start = [str(root / 'codex'), '-c', 'printf "OpenAI Codex\\nWaiting for your first message\\n"; while IFS= read -r line; do :; done', '--no-daemon']
        # 'shared': a Codex on the shared daemon, the one that gets the unbound note.
        if os.environ['MOORING_FIXTURE_UNBOUND_AGENT'] == 'shared': start.pop()
    rpc(root, {'Launch': {'id': 'pstart', 'space': 's0', 'argv': start, 'cwd': str(root / 'projects/工作空间'), 'cols': 100, 'rows': 35}})
    def leaf(p): return {'Leaf': p}
    def split(a, b, axis): return {'Split': {'axis': axis, 'ratio': 5000, 'first': a, 'second': b}}
    for id, title, task, layout in [('feedback', '标签命名依旧有问题', 'task0', split(leaf('p0'), split(leaf('p1'), leaf('p2'), 'Down'), 'Right')), ('start', '健身', 'task1', leaf('pstart'))]:
        if child_sources and id == 'feedback':
            layout = split(leaf(child_sources[0][0]), leaf(child_sources[1][0]), 'Right')
            title, task = '子 Agent 对照', None
        edit(root, {'CreateTab': {'tab': {'id': id, 'space': 's0', 'title': title, 'default_task': task, 'closed': False, 'layout': layout}}})
    if os.environ.get('MOORING_FIXTURE_UNLINKED'):
        # The placeholder rows from the host's own recognition, not typed in here: a Claude that
        # believes it is a child session, one yet to say anything, a Codex on the shared daemon
        # (a title, no log), and a program reporting its own status. The child session is a small
        # compiled program: macOS hides the environment of Apple's own /bin/sh from the host, which
        # would then never see the variable. It starts from a script, so the shell before its
        # `exec` does not already read as a Claude.
        (root / 'claude').symlink_to('/bin/sh')
        (root / 'child').mkdir()
        (root / 'child/hold.c').write_text('#include <unistd.h>\nint main(void) { for (;;) pause(); }\n')
        subprocess.run(['cc', '-o', str(root / 'child/claude'), str(root / 'child/hold.c')], check=True)
        hold = 'while IFS= read -r line; do :; done'
        report = 'printf "\\033]7501;state=working:app=deploy:progress=30:msg=6YOo572y5Lit\\033\\\\"; ' + hold
        child = root / 'child/start.sh'
        child.write_text(f'export CLAUDE_CODE_CHILD_SESSION=1\nexec {shlex.quote(str(root / "child/claude"))}\n')
        terminals = [('punlinked-claude', ['/bin/sh', str(child)]),
                     ('punlinked-first', [str(root / 'claude'), '-c', hold]),
                     ('punlinked-codex', [str(root / 'codex'), '-c', 'printf "\\033]0;fixture\\007"; ' + hold]),
                     ('punlinked-program', ['/bin/sh', '-c', report])]
        for id, argv in terminals:
            r = rpc(root, {'Launch': {'id': id, 'space': 's0', 'argv': argv, 'cwd': str(root / 'projects/工作空间'), 'cols': 90, 'rows': 35}}); assert 'Error' not in r, r
            time.sleep(1)
        layout = split(split(leaf('punlinked-claude'), leaf('punlinked-first'), 'Down'), split(leaf('punlinked-codex'), leaf('punlinked-program'), 'Down'), 'Right')
        # A space with such a terminal and no session at all.
        r = rpc(root, {'Launch': {'id': 'punlinked-only', 'space': 's5', 'argv': [str(root / 'codex'), '-c', 'printf "\\033]0;fixture\\007"; ' + hold], 'cwd': str(root / 'projects/工作空间'), 'cols': 90, 'rows': 35}}); assert 'Error' not in r, r
        edit(root, {'CreateTab': {'tab': {'id': 'unlinked-only', 'space': 's5', 'title': '未关联', 'default_task': None, 'closed': False, 'layout': leaf('punlinked-only')}}})
        edit(root, {'CreateTab': {'tab': {'id': 'unlinked', 'space': 's0', 'title': '未关联', 'default_task': None, 'closed': False, 'layout': layout}}})
    while True:
        w = rpc(root, 'Workspace')['Workspace']
        if len(w['agent_sessions']) >= 40: break
        assert time.monotonic() < deadline, 'index timeout'; time.sleep(.1)
    for n in range(3):
        t = next(t for t in w['terminals'] if t['id'] == f'p{n}')
        hook = {'runtime': 'Codex', 'pid': t['pid'], 'cli_session_id': f'visual-{n}', 'transcript': str(logs / f'visual-{n}.jsonl'), 'ended': False, 'event': None}
        if history and n == 1:
            hook.update(terminal=t['id'], ended=True)
        r = rpc(root, {'Hook': hook}); assert 'Error' not in r, r
        session = next(s for s in rpc(root, 'Workspace')['Workspace']['agent_sessions'] if s['cli_session_id'] == f'visual-{n}')
        edit(root, {'AssignTask': {'id': session['id'], 'task': 'task0'}})
        if n == 0:
            edit(root, {'AddTaskNote': {'task': 'task0', 'session': session['id'], 'text': '查清了：标签名取自第一句话，恢复会话后第一句话变了。下一步改成只取一次。'}})
        if n == 1:
            edit(root, {'AddTaskNote': {'task': 'task0', 'session': session['id'], 'text': '改好并补了测试，恢复后名字不再变。要你定：已经改乱的旧标签要不要批量修？'}})
    if os.environ.get('MOORING_FIXTURE_BOARD'):
        # What a narrow column has to hold: a long agent name beside 「开始」, a title too long for two lines.
        edit(root, {'AddTask': {'id': 'long0', 'space': 's0', 'title': 'Eval 建立 agent的评估 质量、费用、效率 每个方面都需要单独打分并写回结果', 'description': '', 'acceptance': [], 'agent': 'Claude'}})
        edit(root, {'AddTask': {'id': 'long1', 'space': 's0', 'title': '周报 + cli 的消费统计等', 'description': '', 'acceptance': [{'id': f'long1-c{i}', 'description': '验收', 'evidence': []} for i in range(5)], 'agent': 'Claude'}})
        for project in (root / 'projects').iterdir():
            if worktrees and project.name == names[0]: continue
            subprocess.run(['git', '-C', str(project), 'init', '-q', '-b', 'feat/consolidate-local-sessions-and-more'], check=True)
        if 'RemoteSpaceGit' in os.environ.get('MOORING_PAGE_LIST', ''):
            repo = root / 'projects' / names[0]
            def branch_git(*args):
                subprocess.run(['git', '-C', str(repo), '-c', 'user.name=Fixture',
                                '-c', 'user.email=fixture@example.test', *args], check=True)
            branch_git('checkout', '-qb', 'topic')
            branch_git('commit', '--no-gpg-sign', '--allow-empty', '-qm', 'base')
            branch_git('remote', 'add', 'origin', '.')
            branch_git('update-ref', 'refs/remotes/origin/main', 'HEAD')
            branch_git('branch', '--set-upstream-to=origin/main')
            branch_git('commit', '--no-gpg-sign', '--allow-empty', '-qm', 'next')
        # A turn with no end, held by a live terminal: only that reaches the running column.
        script = 'exec 3<' + shlex.quote(str(logs / 'visual-4.jsonl')) + '; while IFS= read -r line; do printf "%s\\n" "$line"; done'
        r = rpc(root, {'Launch': {'id': 'p4', 'space': 's0', 'argv': [str(root / 'codex'), '-c', script], 'cwd': str(root / 'projects/工作空间'), 'cols': 90, 'rows': 35}}); assert 'Error' not in r, r
        while True:
            t = next(t for t in rpc(root, 'Workspace')['Workspace']['terminals'] if t['id'] == 'p4')
            if t.get('pid'): break
            assert time.monotonic() < deadline + 30, 'terminal timeout'; time.sleep(.1)
        time.sleep(1)
        r = rpc(root, {'Hook': {'runtime': 'Codex', 'pid': t['pid'], 'cli_session_id': 'visual-4', 'transcript': str(logs / 'visual-4.jsonl'), 'ended': False, 'event': None}}); assert 'Error' not in r, r
        if os.environ.get('MOORING_FIXTURE_UNLINKED'):
            # 今天 and 更早 hold conversations whose terminal has ended: run each in one, stop it.
            closed = [3, 5, 6, 7, 8, 10, 11, 13, 14, 15]
            for n in closed:
                r = rpc(root, {'Launch': {'id': f'pc{n}', 'space': f's{n // 8}', 'argv': [str(root / 'codex'), '-c', 'while IFS= read -r line; do :; done'], 'cwd': str(root / 'projects' / names[n // 8]), 'cols': 90, 'rows': 35}}); assert 'Error' not in r, r
            time.sleep(1)
            for n in closed:
                t = next(t for t in rpc(root, 'Workspace')['Workspace']['terminals'] if t['id'] == f'pc{n}')
                r = rpc(root, {'Hook': {'runtime': 'Codex', 'pid': t['pid'], 'cli_session_id': f'visual-{n}', 'transcript': str(logs / f'visual-{n}.jsonl'), 'ended': False, 'event': None}}); assert 'Error' not in r, r
            time.sleep(1)
            for n in closed: rpc(root, {'Stop': {'id': f'pc{n}'}})
            time.sleep(1)
        if os.environ.get('MOORING_FIXTURE_FRESH'):
            # A Codex just opened, nothing said to it yet: on top, not in 已完成 (12-01).
            fresh = logs / 'visual-fresh.jsonl'
            fresh.write_text(json.dumps({'timestamp': now - 30, 'type': 'session_meta', 'payload': {'id': 'visual-fresh', 'cwd': str(root / 'projects/工作空间'), 'source': 'cli', 'originator': 'codex-tui', 'thread_source': 'user'}}) + '\n')
            r = rpc(root, {'Launch': {'id': 'pfresh', 'space': 's0', 'argv': [str(root / 'codex'), '-c', 'while IFS= read -r line; do :; done'], 'cwd': str(root / 'projects/工作空间'), 'cols': 90, 'rows': 35}}); assert 'Error' not in r, r
            time.sleep(1)
            t = next(t for t in rpc(root, 'Workspace')['Workspace']['terminals'] if t['id'] == 'pfresh')
            r = rpc(root, {'Hook': {'runtime': 'Codex', 'pid': t['pid'], 'cli_session_id': 'visual-fresh', 'transcript': str(fresh), 'ended': False, 'event': None}}); assert 'Error' not in r, r
            # In a tab of its own: a session in no tab is a closed one, listed with the history.
            edit(root, {'CreateTab': {'tab': {'id': 'fresh', 'space': 's0', 'title': '新开的', 'default_task': None, 'closed': False, 'layout': {'Leaf': 'pfresh'}}}})
            time.sleep(1)
        for s in rpc(root, 'Workspace')['Workspace']['agent_sessions']:
            if s['cli_session_id'] in ('visual-9', 'visual-17', 'visual-25'):
                edit(root, {'SetOutcome': {'id': s['id'], 'outcome': 'Completed', 'seen': None}})
    if os.environ.get('MOORING_FIXTURE_STEPS'):
        import visual_steps_fixture
        visual_steps_fixture.prepare(BIN / 'fibo', root, edit)
        if os.environ.get('MOORING_FIXTURE_MANAGER'):
            r = rpc(root, {'StartManager': {'agent': 'Claude', 'terminal': 'manager'}})
            assert 'Error' not in r, r
    state = {'root': str(root), 'home': str(home), 'host': host.pid}; STATE.write_text(json.dumps(state)); print(state)
else:
    s = json.loads(STATE.read_text()); root = pathlib.Path(s['root']); home = pathlib.Path(s['home'])
    if sys.argv[1] == 'capture':
        directory = pathlib.Path(sys.argv[2]).resolve(); directory.mkdir(parents=True, exist_ok=True)
        env = {'PATH': '/usr/bin:/bin:/usr/sbin:/sbin', 'HOME': str(home), 'CODEX_HOME': str(home / '.codex'), 'CLAUDE_CONFIG_DIR': str(home / '.claude'), 'LANG': 'en_US.UTF-8', 'GPUI_PAUSE_IDLE_DISPLAY_LINK': '1', 'MOORING_PAGE_EVIDENCE': '1',
               'MOORING_PAGE_LIST': os.environ.get('MOORING_PAGE_LIST', 'TodoNew,TodoNewBare,TodoNewChecks,TodoDetail,TodoDetailAttach,TodoDetailFull,TodoDetailDone')}
        # MOORING_LANG=en|zh renders the window in that language; without it the private HOME
        # has no choice saved and the window follows this Mac's language.
        if os.environ.get('MOORING_LANG'): env['MOORING_LANG'] = os.environ['MOORING_LANG']
        if 'KeyboardWalk' in env['MOORING_PAGE_LIST'].split(','):
            env['MOORING_PLUGIN_CATALOG'] = str(BASE / 'plugins')
        if os.environ.get('MOORING_FIXTURE_CHILD_ADAPTERS'): env['MOORING_FIXTURE_CHILD_ADAPTERS'] = os.environ['MOORING_FIXTURE_CHILD_ADAPTERS']
        # The Search page types this instead of its default query (反馈).
        if os.environ.get('MOORING_SEARCH_QUERY'): env['MOORING_SEARCH_QUERY'] = os.environ['MOORING_SEARCH_QUERY']
        if os.environ.get('MOORING_SETTINGS_QUERY'): env['MOORING_SETTINGS_QUERY'] = os.environ['MOORING_SETTINGS_QUERY']
        if os.environ.get('MOORING_WHY_EVIDENCE'): env['MOORING_WHY_EVIDENCE'] = '1'
        result = subprocess.run([str(BIN / 'fibo-app'), '--runtime', str(root / 'runtime'), '--visual-evidence', str(directory)], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120)
        if (root / 'fake-gh/gh.calls').is_file():
            (directory / 'gh.calls').write_bytes((root / 'fake-gh/gh.calls').read_bytes())
        (directory / 'native-render.log').write_bytes(result.stdout); assert result.returncode == 0, result.stdout.decode()[-4000:]
        print('native captures', sorted(p.name for p in directory.glob('*-native.png')))
    elif sys.argv[1] == 'readback':
        w = rpc(root, 'Workspace')['Workspace']
        print(json.dumps([t for t in w['tasks'] if t['id'] == 'task0'], ensure_ascii=False, indent=1)[:3000])
        print(json.dumps({k: v['evidence'] for k, v in w['content'].items()}, ensure_ascii=False)[:3000])
    elif sys.argv[1] == 'stop':
        # The capture run stops the host it used; then there is nothing left to stop.
        try:
            for t in rpc(root, 'Workspace')['Workspace']['terminals']: rpc(root, {'Stop': {'id': t['id']}})
            os.kill(s['host'], 15)
        except (ConnectionRefusedError, FileNotFoundError, ProcessLookupError):
            pass
