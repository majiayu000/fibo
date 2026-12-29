"""Host cost of a window's refresh without a window.
usage: perf-refresh.py RUN_DIR BINDIR COUNT [EVIDENCE.json]

Take over a perf-fixture.py host, then for each log line wait for a publication
and read one Brief(since, Workspace). The caller owns the fixture and must run
perf-fixture.py stop RUN_DIR even after a failure.
"""
import contextlib
import ctypes
import functools
import importlib.util
import json
import pathlib
import signal
import socket
import sqlite3
import subprocess
import sys
import time

spec = importlib.util.spec_from_file_location('pf', pathlib.Path(__file__).with_name('perf-fixture.py'))
pf = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pf)


class V4(ctypes.Structure):
    # rusage_info_v4: ri_resident_size and ri_instructions, after ri_uuid.
    _fields_ = [('uuid', ctypes.c_uint8 * 16), ('fields', ctypes.c_uint64 * 40)]


@functools.lru_cache(maxsize=1)
def system():
    return ctypes.CDLL('/usr/lib/libSystem.B.dylib', use_errno=True)


def usage(pid):
    data = V4()
    if system().proc_pid_rusage(pid, 4, ctypes.byref(data)) != 0:
        raise OSError(ctypes.get_errno(), f'could not sample fixture host {pid}')
    return data.fields[29], data.fields[6]


# macOS keeps large freed buffers resident and lets go of them when it likes: 13.5 MiB of the
# 104 sampled here, gone in some runs of the very same tree (90.97 and 103.30 MiB in CI on
# 2026-12-23) and still there in others. Without that cache a sample holds what the host uses.
# Mapping them anew costs up to 2 M of the 27 M instructions a refresh took that day.
NO_CACHE = {'MallocLargeCache': '0'}


# The replacement must not take the terminals until stop() can find it. A
# parent killed before the atomic state update closes the pipe without writing:
# the waiting child exits. exec keeps the recorded PID and process group.
AWAIT_OWNER = """import os, sys
if os.read(0, 1) == b'1':
    os.execv(sys.argv[1], sys.argv[1:])
"""


def takeover(root, bindir):
    state_file = root / 'state.json'
    state = json.loads(state_file.read_text())
    previous = state['host']
    started = state['processes'][str(previous)][3]
    if state['root'] != str(root) or pf.processes()[previous][3] != started:
        raise RuntimeError('fixture no longer owns the previous host')
    host = None
    try:
        with (root / 'host.log').open('a') as log:
            host = subprocess.Popen(
                [sys.executable, '-I', '-S', '-c', AWAIT_OWNER, str(bindir / 'fibo'),
                 'serve', '--runtime', str(root / 'runtime'), '--takeover'],
                env={**pf.host_environment(root / 'home'), **NO_CACHE}, stdin=subprocess.PIPE,
                stdout=subprocess.DEVNULL, stderr=log, start_new_session=True,
            )
        # Keep the inherited PTYs and record the replacement before waiting on it.
        # In particular, when both builds use the same path, only this PID counts.
        state['host'] = host.pid
        state['processes'][str(host.pid)] = pf.processes()[host.pid]
        pending = state_file.with_suffix('.next')
        pending.write_text(json.dumps(state))
        pending.replace(state_file)
        host.stdin.write(b'1')
        host.stdin.close()
        deadline = time.monotonic() + 60
        while host.poll() is None and time.monotonic() < deadline:
            old = pf.processes().get(previous)
            if old is None or old[3] != started or 'Z' in old[2]:
                try:
                    if pf.rpc(root, 'RecognitionStatus', timeout=2)['Recognition']['phase'] == 'Healthy':
                        return host
                except (OSError, AssertionError):
                    pass  # The new listener may not have been published yet.
            time.sleep(.1)
        raise RuntimeError(f'fixture takeover failed for pid {host.pid}')
    except BaseException:
        if host is not None:
            host.stdin.close()
            if host.poll() is None:
                host.terminate()  # This unreaped child only; the caller still owns the PTYs.
            host.wait(timeout=10)
        raise


def connect(root):
    stream = socket.socket(socket.AF_UNIX)
    stream.settimeout(30)
    stream.connect(str(root / 'runtime/workbench.sock'))
    pf.send(stream, {'Hello': {'major': 3}})
    pf.receive(stream)
    return stream


def verify_first(first, visible):
    # A full reply starts in the store's row order. Every visible synthetic
    # transcript has one card, including the workflow subagents in SUB runs.
    rows = [(s['id'], s['cli_session_id']) for s in first['sessions']]
    if (first['base'], rows, first['order'], first['gone']) != (None, visible, None, []):
        raise RuntimeError('initial sessions do not match the visible fixture in store order')
    if set(first['content']) != {session for session, _ in visible}:
        raise RuntimeError('initial cards do not match the visible session IDs')
    target, = [s for s in first['sessions'] if s['cli_session_id'] == 'perf-1']
    return target


def verify_sessions(delta, target, updated):
    # Another reply in the same second need not change session metadata.
    current = {**target, 'updated': max(target['updated'], updated)}
    expected = [] if current == target else [current]
    if (delta['sessions'], delta['order']) != (expected, None):
        raise RuntimeError('refresh must send only changed target metadata and no reordered list')
    return current


def verify_delta(delta, since, session, message):
    received = (delta['base'], {k: v['last_reply'] for k, v in delta['content'].items()}, delta['gone'])
    expected = (since, {session: message}, [])
    if received != expected:
        raise RuntimeError(f'wrong refresh: expected {expected}, got {received}')


def measure(root, host, count, *, method='Brief'):
    """The gate budgets Brief. The small fixture also exercises a current client's BriefAll."""
    if count <= 0:
        raise ValueError('a refresh probe needs a positive count')
    log_file = root / 'home/.codex/sessions/perf-1.jsonl'
    with contextlib.closing(sqlite3.connect(root / 'runtime/workbench.sqlite')) as db:
        indexed = db.execute('SELECT count(*) FROM log_files').fetchone()[0]
        stored, old_stored, bound = db.execute(
            "SELECT count(*), sum(cli_session_id LIKE 'perf-old-%'), sum(terminal_id IS NOT NULL) "
            "FROM agent_sessions").fetchone()
        visible = db.execute("SELECT id, cli_session_id FROM agent_sessions "
                             "WHERE cli_session_id NOT LIKE 'perf-old-%' ORDER BY rowid").fetchall()
    with connect(root) as stream, connect(root) as status:
        def brief(since):
            pf.send(stream, {method: [since, 'Workspace']})
            return pf.receive(stream)['WorkspaceDelta']

        pf.send(status, 'WatchRecognition')
        pf.receive(status)
        first = brief(None)
        sessions = first['sessions']
        target = verify_first(first, visible)
        since = first['stamp']
        revision = first['rest']['revision']
        start, peak = usage(host.pid)
        t0 = time.monotonic()
        for i in range(count):
            message = f'{host.pid} 第 {i} 步'
            timestamp = int(time.time())
            with log_file.open('a') as f:
                f.write(json.dumps({'timestamp': timestamp, 'type': 'event_msg',
                                    'payload': {'type': 'agent_message', 'message': message}},
                                   ensure_ascii=False) + '\n')
            # Do not poll Brief or treat an empty delta as a cheap refresh.
            deadline = time.monotonic() + 30
            while pf.receive(status)['Recognition']['workspace_revision'] <= revision:
                if time.monotonic() >= deadline:
                    raise TimeoutError(f'no workspace change for refresh {i}')
            delta = brief(since)
            verify_delta(delta, since, target['id'], message)
            target = verify_sessions(delta, target, max(timestamp, log_file.stat().st_mtime_ns // 10**9))
            since = delta['stamp']
            revision = delta['rest']['revision']
            end, rss = usage(host.pid)
            peak = max(peak, rss)
        elapsed = time.monotonic() - t0
    if host.poll() is not None or end < start or rss <= 0:
        raise RuntimeError('invalid host usage sample')
    return dict(indexed=indexed, stored=stored, old_stored=old_stored, bound=bound, sent=len(sessions),
                old_sent=sum(s['cli_session_id'].startswith('perf-old-') for s in sessions),
                refreshes=count, instructions=end - start, rss_bytes=rss, peak_rss_bytes=peak,
                seconds=elapsed)


def main():
    signal.signal(signal.SIGTERM, pf.interrupted)
    root = pathlib.Path(sys.argv[1]).resolve()
    bindir = pathlib.Path(sys.argv[2]).resolve()
    count = int(sys.argv[3])
    host = takeover(root, bindir)
    print('host', host.pid, flush=True)
    time.sleep(5)  # Let startup work settle outside the measured interval.
    result = measure(root, host, count)
    millions = result['instructions'] / 1e6
    print(f'{bindir.name} host {host.pid}: {millions / count:.2f} M instr per refresh, '
          f'{millions / result["seconds"]:.0f} M/s, {result["rss_bytes"] / 2**20:.2f} MiB RSS; '
          f'{result["peak_rss_bytes"] / 2**20:.2f} MiB max sampled RSS; '
          f'{result["indexed"]} logs, {result["stored"]} stored, {result["sent"]} sent, '
          f'{result["old_sent"]} old sent, verified {count} of {count} refreshes')
    if len(sys.argv) > 4:
        pathlib.Path(sys.argv[4]).write_text(json.dumps(result, indent=2) + '\n')


if __name__ == '__main__':
    main()
