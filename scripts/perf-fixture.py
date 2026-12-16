#!/usr/bin/env python3
"""A large isolated workbench for the window's CPU probe: N Codex sessions over 8 spaces,
T terminals in tabs of three panes, each bound to a session so the sidebar lists them
(2000 and 60 by default, near a long-used install), each log with an account-limit
reading as Codex writes one. No model calls, credentials or user
data. Needs `cargo build --release -p fibo-host -p fibo-app --features
fibo-app/visual-test`; BIN_DIR is where those binaries are.

  python3 scripts/perf-fixture.py prepare RUN_DIR BIN_DIR [N] [T] [SPIN]  # SPIN terminals print a spinner
  python3 scripts/perf-fixture.py probe RUN_DIR BIN_DIR OUT frames-pane,frames-main,redraw-check
  python3 scripts/perf-fixture.py coverage RUN_DIR BIN_DIR OUT  # history, log index and pane plugins
  python3 scripts/perf-fixture.py handoff RUN_DIR BIN_DIR OUT   # 7700 sessions, 24 live PTYs
  python3 scripts/perf-fixture.py live RUN_DIR BIN_DIR [SECS]   # the real window on screen, CPU over SECS
  python3 scripts/perf-fixture.py stop RUN_DIR

Use a fresh RUN_DIR for each prepare; stop it even when a probe fails.
The recorded process groups also cover children left after a probe quits the host. MOORING_NO_CATCH_UP=1
is passed through for redraw-check; NORUN=1 at prepare leaves no turn running, so no
clock ticks the sidebar. FEWNEED=1 leaves little to act on, so the running rows fit the
list's limit. MACHINE=1 at prepare configures a machine that never connects.
"""
import json, os, pathlib, re, signal, socket, sqlite3, struct, subprocess, sys, time
def read(s, n):
    b = b''
    while len(b) < n:
        c = s.recv(n - len(b)); assert c, 'closed'; b += c
    return b
def send(s, o):
    b = b'\1' + json.dumps(o).encode(); s.sendall(struct.pack('>I', len(b)) + b)
def receive(s): return json.loads(read(s, struct.unpack('>I', read(s, 4))[0])[1:])
def rpc(root, o, timeout=30):
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(timeout); s.connect(str(pathlib.Path(root) / 'runtime/workbench.sock'))
        send(s, {'Hello': {'major': 3}}); receive(s); send(s, o); return receive(s)
def edit(root, o):
    r = rpc(root, {'Edit': {'edit': o}}); assert 'Error' not in r, r; return r
def processes():
    rows = subprocess.check_output(['ps', '-axo', 'pid=,ppid=,pgid=,stat=,lstart='], text=True)
    return {int(p): (int(parent), int(group), status, started.strip())
            for p, parent, group, status, started in (line.split(None, 4) for line in rows.splitlines())}


def owned_processes(table, roots):
    owned = set(roots)
    while True:
        more = {p for p, (parent, *_) in table.items() if parent in owned} - owned
        if not more:
            return {p: table[p] for p in owned if p in table}
        owned.update(more)


def stop_tree(pid, recorded=None):
    """Only this fixture's process groups, including children whose host already exited."""
    table = processes()
    if recorded is None:
        recorded = owned_processes(table, [pid])
    roots = [p for p, row in recorded.items() if p in table and table[p][3] == row[3]]
    targets = owned_processes(table, roots)
    for sig in (signal.SIGTERM, signal.SIGKILL):
        current = processes()
        alive = {p: row for p, row in targets.items()
                 if p in current and current[p][3] == row[3] and 'Z' not in current[p][2]}
        if not alive:
            return
        for group in {row[1] for row in alive.values()}:
            if group == os.getpgrp():
                raise RuntimeError('fixture unexpectedly shares the caller process group')
            try:
                os.killpg(group, sig)
            except ProcessLookupError:
                pass
            except PermissionError:
                # XNU killpg returns EPERM when a group's remaining members became zombies
                # between the ps snapshot and killpg (e.g. PTY SIGHUP as the host exits).
                for member, row in alive.items():
                    if row[1] == group:
                        try:
                            os.kill(member, sig)
                        except ProcessLookupError:
                            pass
        deadline = time.monotonic() + 3
        while time.monotonic() < deadline:
            current = processes()
            if not any(p in current and current[p][3] == row[3] and 'Z' not in current[p][2]
                       for p, row in targets.items()):
                return
            time.sleep(.1)
    raise RuntimeError(f'fixture processes did not exit: {pid}')


def stop(root):
    state_file = root / 'state.json'
    if not state_file.exists():
        return  # prepare failed before it started a host
    state = json.loads(state_file.read_text())
    stop_tree(state['host'], {int(p): row for p, row in state['processes'].items()})
    state_file.unlink()


def interrupted(signum, _frame):
    raise KeyboardInterrupt(f'interrupted by signal {signum}')


names = ['工作空间', 'sys', '模型上线 work', 'mooring', 'codex-mall', 'blog', 'notes', 'infra']


def host_environment(home):
    return {'PATH': '/usr/bin:/bin:/usr/sbin:/sbin', 'HOME': str(home), 'CODEX_HOME': str(home / '.codex'), 'CLAUDE_CONFIG_DIR': str(home / '.claude'), 'LANG': 'en_US.UTF-8'}


def prepare(root, bindir, N=2000, T=60, SPIN=0):
    root.mkdir(parents=True, exist_ok=True)
    home = root / "home"
    host = None
    try:
        logs = home / '.codex/sessions'; logs.mkdir(parents=True); (home / '.claude/projects').mkdir(parents=True)
        now = int(time.time())
        for n in range(N):
            sp = names[n % 8]; project = root / 'projects' / sp / (f'sub{n % 5}' if n % 3 else ''); project.mkdir(parents=True, exist_ok=True)
            stamp = now - 60 * (n + 1) * 3; cid = f'perf-{n}'
            rec = [(stamp - 3600, 'session_meta', {'id': cid, 'cwd': str(project), 'source': 'cli', 'originator': 'codex-tui', 'thread_source': 'user'}),
                   (stamp - 3600, 'event_msg', {'type': 'user_message', 'message': f'任务 {n}：修一下 {sp} 里的问题'}),
                   (stamp - 3600, 'event_msg', {'type': 'task_started', 'turn_id': cid + '-turn'}),
                   (stamp - 1800, 'event_msg', {'type': 'token_count', 'rate_limits': {'primary': {'used_percent': 40.0, 'window_minutes': 300, 'resets_at': now + 3600}, 'secondary': None}})]
            g = n % 10
            if os.environ.get('FEWNEED') and g != 9: g = 0 if n % 500 == 0 else 8  # few to act on, so the rows running are listed
            if g == 0: rec.append((stamp, 'event_msg', {'type': 'request_user_input', 'message': '要不要继续？', 'questions': [{'question': '要不要继续？', 'options': [{'label': '继续'}, {'label': '停'}]}]}))
            elif g < 7: rec.append((stamp, 'event_msg', {'type': 'task_complete', 'last_agent_message': '已完成，请核对。'}))
            elif g != 9 or os.environ.get('NORUN'): rec.append((stamp, 'event_msg', {'type': 'turn_aborted'}))
            else:
                # The running turn has changed a file, so its row in 在跑 has a second line
                # (`正在改 mod3.rs`, #516) and the probes draw rows that tall.
                path = f'src/mod{n % 7}.rs'; call = f'{cid}-patch'
                rec += [(stamp - 900, 'response_item', {'type': 'function_call', 'name': 'apply_patch', 'call_id': call, 'arguments': json.dumps({'input': f'*** Begin Patch\n*** Update File: {path}\n@@\n+fixed\n-broken\n*** End Patch'})}),
                        (stamp - 900, 'response_item', {'type': 'function_call_output', 'call_id': call, 'output': f'Success. Updated the following files:\nM {path}'})]
            (logs / (cid + '.jsonl')).write_text(''.join(json.dumps({'timestamp': at, 'type': t, 'payload': p}, ensure_ascii=False) + '\n' for at, t, p in rec))
            os.utime(logs / (cid + '.jsonl'), (stamp, stamp))
        # SUB=K: K finished subagents, hidden from the lists but in the snapshot, spread over
        # 40 parents as a Workflow leaves them (a real install had 671 of 1540).
        for k in range(int(os.environ.get('SUB') or 0)):
            parent = (k % 40) * max(1, N // 40); sp = names[parent % 8]
            project = root / 'projects' / sp / (f'sub{parent % 5}' if parent % 3 else '')
            stamp = now - 60 * (parent + 1) * 3 - k; cid = f'perf-sub-{k}'
            rec = [(stamp - 600, 'session_meta', {'id': cid, 'cwd': str(project), 'source': {'subagent': {'thread_spawn': {'parent_thread_id': f'perf-{parent}', 'agent_path': f'worker-{k}'}}}, 'originator': 'codex-tui', 'thread_source': 'subagent'}),
                   (stamp - 600, 'event_msg', {'type': 'user_message', 'message': f'子任务 {k}'}),
                   (stamp - 600, 'event_msg', {'type': 'task_started', 'turn_id': cid + '-turn'}),
                   (stamp, 'event_msg', {'type': 'task_complete', 'last_agent_message': '子任务完成。'})]
            (logs / (cid + '.jsonl')).write_text(''.join(json.dumps({'timestamp': at, 'type': t, 'payload': p}, ensure_ascii=False) + '\n' for at, t, p in rec))
            os.utime(logs / (cid + '.jsonl'), (stamp, stamp))
        N += int(os.environ.get('SUB') or 0)
        # OLD=K: K sessions from over a week ago, kept by the host but not sent (a real
        # install held 5068 for 1540 sent).
        for k in range(int(os.environ.get('OLD') or 0)):
            sp = names[k % 8]; project = root / 'projects' / sp
            stamp = now - 10 * 86400 - 60 * k; cid = f'perf-old-{k}'
            rec = [(stamp - 600, 'session_meta', {'id': cid, 'cwd': str(project), 'source': 'cli', 'originator': 'codex-tui', 'thread_source': 'user'}),
                   (stamp - 600, 'event_msg', {'type': 'user_message', 'message': f'老任务 {k}'}),
                   (stamp, 'event_msg', {'type': 'task_complete', 'last_agent_message': '做完了。'})]
            (logs / (cid + '.jsonl')).write_text(''.join(json.dumps({'timestamp': at, 'type': t, 'payload': p}, ensure_ascii=False) + '\n' for at, t, p in rec))
            os.utime(logs / (cid + '.jsonl'), (stamp, stamp))
        env = host_environment(home)
        with (root / 'host.log').open('w') as log:
            host = subprocess.Popen([str(bindir / 'fibo'), 'serve', '--runtime', str(root / 'runtime')], env=env, stdout=subprocess.DEVNULL, stderr=log, start_new_session=True)
        state = {'root': str(root), 'home': str(home), 'host': host.pid, 'processes': owned_processes(processes(), [host.pid])}
        (root / 'state.json').write_text(json.dumps(state))
        deadline = time.monotonic() + 300
        while not (root / 'runtime/workbench.sock').exists():
            assert host.poll() is None and time.monotonic() < deadline; time.sleep(.05)
        if int(os.environ.get('OLD') or 0):
            # The index never binds a log already a week old; write the rows a host that
            # bound them when they were new would have kept, then start it again.
            old = int(os.environ['OLD']); db = root / 'runtime/workbench.sqlite'
            while sqlite3.connect(db).execute("SELECT count(*) FROM log_files WHERE path LIKE '%perf-old-%'").fetchone()[0] < old:
                assert host.poll() is None and time.monotonic() < deadline; time.sleep(.5)
            stop_tree(host.pid); host.wait(timeout=10)
            with sqlite3.connect(db) as c:
                c.executemany("INSERT INTO agent_sessions(id,runtime,cli_session_id,terminal_id,is_current,task_id,outcome,deferred_reason,deferred_until,updated,cwd,transcript) VALUES(?,'Codex',?,NULL,0,NULL,'Open',NULL,NULL,?,?,?)",
                              [(f'old-{k}', f'perf-old-{k}', now - 10 * 86400 - 60 * k, str(root / 'projects' / names[k % 8]), str(logs / f'perf-old-{k}.jsonl')) for k in range(old)])
            (root / 'runtime/workbench.sock').unlink(missing_ok=True)
            with (root / 'host.log').open('a') as log:
                host = subprocess.Popen([str(bindir / 'fibo'), 'serve', '--runtime', str(root / 'runtime')], env=env, stdout=subprocess.DEVNULL, stderr=log, start_new_session=True)
            state['host'] = host.pid; state['processes'] = owned_processes(processes(), [host.pid]); (root / 'state.json').write_text(json.dumps(state))
            while not (root / 'runtime/workbench.sock').exists():
                assert host.poll() is None and time.monotonic() < deadline; time.sleep(.05)
        (root / 'codex').symlink_to('/bin/sh')
        for n, name in enumerate(names): edit(root, {'AddSpace': {'id': f's{n}', 'name': name, 'cwd': str(root / 'projects' / name)}})
        for n in range(T):
            sp = n % 8
            spin = 'i=0; while :; do i=$((i+1)); printf "\\r· Thinking… %d tokens" $i; sleep 0.1; done'
            argv = [str(root / 'codex'), '-c', spin if n < SPIN else 'while :; do sleep 3600; done']
            r = rpc(root, {'Launch': {'id': f'p{n}', 'space': f's{sp}', 'argv': argv, 'cwd': str(root / 'projects' / names[sp]), 'cols': 100, 'rows': 35}}); assert 'Error' not in r, r
        for k in range(T // 4):
            ids = [f'p{4*k+i}' for i in range(4)]
            lay = {'Split': {'axis': 'Right', 'ratio': 5000, 'first': {'Leaf': ids[0]}, 'second': {'Split': {'axis': 'Down', 'ratio': 5000, 'first': {'Leaf': ids[1]}, 'second': {'Leaf': ids[2]}}}}}
            edit(root, {'CreateTab': {'tab': {'id': f'tab{k}', 'space': f's{(4*k) % 8}', 'title': f'标签 {k}', 'default_task': None, 'closed': False, 'layout': lay}}})
        while True:
            w = rpc(root, 'Workspace')['Workspace']
            if len(w['agent_sessions']) >= N: break
            assert time.monotonic() < deadline, ('index timeout', len(w['agent_sessions'])); time.sleep(.5)
        for n in range(min(T, N)):
            t = next(t for t in w['terminals'] if t['id'] == f'p{n}')
            r = rpc(root, {'Hook': {'runtime': 'Codex', 'pid': t['pid'], 'cli_session_id': f'perf-{n}', 'transcript': str(logs / f'perf-{n}.jsonl'), 'ended': False, 'event': None}}); assert 'Error' not in r, r
        w = rpc(root, 'Workspace')['Workspace']
        bound = sum(1 for s in w['agent_sessions'] if s.get('terminal'))
        if os.environ.get('MACHINE'):  # a machine that never connects, for the column's layouts
            config = home / '.config/fibo'; config.mkdir(parents=True, exist_ok=True)
            (config / 'machines.json').write_text('[{"host": "fibo-perf-nowhere.invalid"}]')
        state['processes'] = owned_processes(processes(), [host.pid])
        (root / 'state.json').write_text(json.dumps(state))
        print('bound', bound)
        print({k: state[k] for k in ('root', 'home', 'host')}, len(w['agent_sessions']), 'sessions', len(w['terminals']), 'terminals', len(w['tabs']), 'tabs')
        return host
    except BaseException:
        if host is not None:
            stop_tree(host.pid)
            host.wait(timeout=5)
            (root / "state.json").unlink(missing_ok=True)
        raise


def handoff(root, bindir, out):
    """Measure the old host's lock-to-ACK freeze with the large #604 workspace."""
    os.environ.update(OLD='5000', SUB='700')
    out.mkdir(parents=True, exist_ok=True)
    old = prepare(root, bindir, N=2000, T=24)
    replacement = None
    recorded = False
    state_file = root / 'state.json'
    try:
        state = json.loads(state_file.read_text())
        before = {t['id']: t['pid'] for t in rpc(root, 'Workspace')['Workspace']['terminals']}
        assert len(before) == 24 and all(before.values()), before
        db_path = root / 'runtime/workbench.sqlite'
        with sqlite3.connect(db_path) as db:
            sessions = db.execute('SELECT count(*) FROM agent_sessions').fetchone()[0]
        assert sessions == 7700, f'expected 7700 stored sessions, found {sessions}'
        with (out / 'replacement.log').open('w') as log:
            replacement = subprocess.Popen(
                [str(bindir / 'fibo'), 'serve', '--runtime', str(root / 'runtime'), '--takeover'],
                env=host_environment(root / 'home'), stdout=subprocess.DEVNULL, stderr=log,
                start_new_session=True,
            )
        # The original PTYs outlive the old host. Keep their saved identities
        # and add the replacement so either failure path can stop the whole fixture.
        state['processes'].update({str(pid): row for pid, row in
                                   owned_processes(processes(), [replacement.pid]).items()})
        next_state = state_file.with_suffix('.next')
        next_state.write_text(json.dumps(state))
        next_state.replace(state_file)
        recorded = str(replacement.pid) in state['processes']
        assert old.wait(timeout=30) == 0, 'previous host did not confirm the takeover'
        deadline = time.monotonic() + 30
        while True:
            remaining = deadline - time.monotonic()
            assert replacement.poll() is None and remaining > 0, 'replacement did not serve'
            try:
                reply = rpc(root, 'Workspace', timeout=min(remaining, 2))
                if 'Workspace' in reply:
                    break
            except (OSError, AssertionError):
                pass  # The replacement has not published the new listener yet.
            time.sleep(.05)
        after = {t['id']: t['pid'] for t in reply['Workspace']['terminals']}
        assert after == before, (before, after)
        samples = re.findall(r'(?:^|: )handed 24 terminals to a newer host; exiting \(frozen_ms=(\d+)\)$',
                             (root / 'host.log').read_text(), re.M)
        assert len(samples) == 1, f'expected one measured handoff, found {samples}'
        print(f'handoff: {sessions} stored sessions, {len(before)} PTYs kept, frozen_ms={samples[0]}')
    finally:
        if not recorded and replacement is not None and replacement.poll() is None:
            stop_tree(replacement.pid)
        stop(root)
        old.wait(timeout=10)
        if replacement is not None:
            replacement.wait(timeout=10)
        (out / 'previous.log').write_bytes((root / 'host.log').read_bytes())


def live(root, bindir, secs, sample=None):
    home = root / 'home'
    env = {'PATH': '/usr/bin:/bin:/usr/sbin:/sbin', 'HOME': str(home), 'CODEX_HOME': str(home / '.codex'), 'CLAUDE_CONFIG_DIR': str(home / '.claude'), 'LANG': 'en_US.UTF-8'}
    app = subprocess.Popen([str(bindir / 'fibo-app'), '--runtime', str(root / 'runtime')], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def cpu():
        t = subprocess.run(['ps', '-o', 'cputime=', '-p', str(app.pid)], capture_output=True, text=True, check=True).stdout.strip()
        m, sec = t.split(':')
        return int(m) * 60 + float(sec)

    try:
        time.sleep(10)
        start, began = cpu(), time.monotonic()
        if sample is None:
            time.sleep(secs)
        else:
            sample(app.pid, secs)
        end, elapsed = cpu(), time.monotonic() - began
        return (end - start) / elapsed * 100
    finally:
        app.terminate()
        app.wait(timeout=10)


def probe(root, bindir, out, plan):
    home = root / 'home'
    out.mkdir(parents=True, exist_ok=True)
    env = {**host_environment(home), 'GPUI_PAUSE_IDLE_DISPLAY_LINK': '1',
           'MOORING_CPU_PROBE': plan, 'PERF_DROP': os.environ.get('PERF_DROP', '')}
    for name in ('MOORING_PERF_NO_COUNTER', 'MOORING_NO_CATCH_UP'):
        if os.environ.get(name):
            env[name] = '1'
    # A result from an older run must not stand in for this one.
    result = out / 'cpu.txt'
    result.unlink(missing_ok=True)
    with (out / 'app.log').open('w') as log:
        run = subprocess.run(
            [str(bindir / 'fibo-app'), '--runtime', str(root / 'runtime'), '--visual-evidence', str(out)],
            env=env, stdout=log, stderr=subprocess.STDOUT, timeout=600,
        )
    if run.returncode == 0 and result.is_file():
        return result.read_text()
    print(f'probe exited {run.returncode}; see {out / "app.log"}')
    return ''


def coverage(root, bindir, out):
    """Exercise the workloads missing from the default window baseline (#528)."""
    os.environ.update(OLD='5000', SUB='700', NORUN='1', MOORING_NO_CATCH_UP='1')
    home = root / 'home'
    plugin = home / '.config/fibo/plugins/perf-coverage'
    plugin.mkdir(parents=True)
    manifests = {
        'plugin': {'id': 'perf-coverage', 'name': 'Performance coverage',
                   'provides': ['hooks', 'decorations'], 'network': False},
        'hooks': {'hooks': [{'id': 'record', 'on': ['command_done'],
                             'command': '(cat; echo) >> "$HOME/perf-coverage-hooks.jsonl"'}]},
        'decorations': {'decorations': [{'id': 'marker', 'place': 'title', 'when': 'shell',
                                         'refresh_s': 3, 'command': 'cat "$HOME/perf-coverage-title"'}]},
    }
    for name, content in manifests.items():
        (plugin / f'{name}.json').write_text(json.dumps({'api': 1, **content}))
    (home / 'perf-coverage-title').write_text('Perf coverage ready\n')
    out.mkdir(parents=True, exist_ok=True)
    host = prepare(root, bindir, N=2000, T=24)
    try:
        sessions = rpc(root, 'Workspace')['Workspace']['agent_sessions']
        ids = sorted(s['id'] for s in sessions
                     if s.get('terminal') is None and s['outcome'] == 'Open')[:100]
        assert len(ids) == 100, f'expected 100 open sessions, found {len(ids)}'
        for outcome in ('Completed', 'Open', 'Completed'):
            for sid in ids:
                edit(root, {'SetOutcome': {'id': sid, 'outcome': outcome, 'seen': None}})
        started = time.monotonic()
        refreshed = rpc(root, 'RefreshAgents')['Workspace']
        elapsed = (time.monotonic() - started) * 1000
        with sqlite3.connect(root / 'runtime/workbench.sqlite') as db:
            logs = db.execute('SELECT count(*) FROM log_files').fetchone()[0]
            history = db.execute('SELECT count(*) FROM outcome_history').fetchone()[0]
        assert logs == 7700, f'expected 7700 indexed logs, found {logs}'
        assert history == len(refreshed['outcome_history']) == 300, (history, 'outcome history')
        assert {s['id'] for s in refreshed['agent_sessions'] if s['outcome'] == 'Completed'} == set(ids)
        host_evidence = (f'RefreshAgents: {logs} indexed logs, {len(refreshed["agent_sessions"])} sent sessions, '
                         f'{history} outcome changes, {len(ids)} completed sessions, {elapsed:.1f} ms wall\n')
        (out / 'host.txt').write_text(host_evidence)
        print(host_evidence, end='', flush=True)

        app_evidence = probe(root, bindir, out, 'coverage-decorations,frames-overview')
        print(app_evidence, end='')
        assert 'coverage-decorations:' in app_evidence, f'no decoration evidence, see {out / "app.log"}'
        assert 'frames-overview:' in app_evidence, f'no board measurement, see {out / "app.log"}'
        hook_log = home / 'perf-coverage-hooks.jsonl'
        assert hook_log.is_file(), 'the command_done hook did not run'
        events = [json.loads(line) for line in hook_log.read_text().splitlines()]
        assert any(e['event'] == 'command_done' and e['exit_code'] == 0 and e['terminal']
                   for e in events), events
        (out / 'hooks.jsonl').write_bytes(hook_log.read_bytes())
        print(f'command_done hook ran: {len(events)} events')
    finally:
        stop(root)
        host.wait(timeout=10)
        (out / 'host.log').write_bytes((root / 'host.log').read_bytes())


def main():
    signal.signal(signal.SIGTERM, interrupted)
    cmd = sys.argv[1]
    root = pathlib.Path(sys.argv[2]).resolve()
    if cmd == 'prepare':
        prepare(root, pathlib.Path(sys.argv[3]).resolve(), *map(int, sys.argv[4:]))
        return
    if cmd == 'stop':
        stop(root)
        return
    if cmd == 'handoff':
        handoff(root, pathlib.Path(sys.argv[3]).resolve(), pathlib.Path(sys.argv[4]).resolve())
        return
    if cmd == 'coverage':
        coverage(root, pathlib.Path(sys.argv[3]).resolve(), pathlib.Path(sys.argv[4]).resolve())
    elif cmd == 'probe':
        print(probe(root, pathlib.Path(sys.argv[3]), pathlib.Path(sys.argv[4]).resolve(), sys.argv[5]))
    elif cmd == 'live':
        secs = int(sys.argv[4]) if len(sys.argv) > 4 else 20
        cpu = live(root, pathlib.Path(sys.argv[3]), secs)
        print(f'live: {cpu:.1f}% of a core over {secs}s')


if __name__ == '__main__':
    main()
