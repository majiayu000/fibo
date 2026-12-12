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


def takeover(root, bindir):
    state_file = root / 'state.json'
    state = json.loads(state_file.read_text())
    previous = state['host']
    started = state['processes'][str(previous)][3]
    if state['root'] != str(root) or pf.processes()[previous][3] != started:
        raise RuntimeError('fixture no longer owns the previous host')
    with (root / 'host.log').open('a') as log:
        host = subprocess.Popen(
            [str(bindir / 'fibo'), 'serve', '--runtime', str(root / 'runtime'), '--takeover'],
            env=pf.host_environment(root / 'home'), stdout=subprocess.DEVNULL, stderr=log,
            start_new_session=True,
        )
    try:
        # Keep the inherited PTYs and record the replacement before waiting on it.
        # In particular, when both builds use the same path, only this PID counts.
        state['host'] = host.pid
        state['processes'][str(host.pid)] = pf.processes()[host.pid]
        pending = state_file.with_suffix('.next')
        pending.write_text(json.dumps(state))
        pending.replace(state_file)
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
        if host.poll() is None:
            pf.stop_tree(host.pid)
        host.wait(timeout=10)
        raise


def connect(root):
    stream = socket.socket(socket.AF_UNIX)
    stream.settimeout(30)
    stream.connect(str(root / 'runtime/workbench.sock'))
    pf.send(stream, {'Hello': {'major': 3}})
    pf.receive(stream)
    return stream


def verify_delta(delta, since, session, message):
    received = (delta['base'], {k: v['last_reply'] for k, v in delta['content'].items()}, delta['gone'])
    expected = (since, {session: message}, [])
    if received != expected:
        raise RuntimeError(f'wrong refresh: expected {expected}, got {received}')


def measure(root, host, count):
    if count <= 0:
        raise ValueError('a refresh probe needs a positive count')
    log_file = root / 'home/.codex/sessions/perf-1.jsonl'
    with contextlib.closing(sqlite3.connect(root / 'runtime/workbench.sqlite')) as db:
        indexed = db.execute('SELECT count(*) FROM log_files').fetchone()[0]
        stored, old_stored, bound = db.execute(
            "SELECT count(*), sum(cli_session_id LIKE 'perf-old-%'), sum(terminal_id IS NOT NULL) "
            "FROM agent_sessions").fetchone()
    with connect(root) as stream, connect(root) as status:
        def brief(since):
            pf.send(stream, {'Brief': [since, 'Workspace']})
            return pf.receive(stream)['WorkspaceDelta']

        pf.send(status, 'WatchRecognition')
        pf.receive(status)
        first = brief(None)
        sessions = first['sessions']
        target, = [s['id'] for s in sessions if s['cli_session_id'] == 'perf-1']
        since = first['stamp']
        revision = first['rest']['revision']
        start, peak = usage(host.pid)
        t0 = time.monotonic()
        for i in range(count):
            message = f'{host.pid} 第 {i} 步'
            with log_file.open('a') as f:
                f.write(json.dumps({'timestamp': int(time.time()), 'type': 'event_msg',
                                    'payload': {'type': 'agent_message', 'message': message}},
                                   ensure_ascii=False) + '\n')
            # Do not poll Brief or treat an empty delta as a cheap refresh.
            deadline = time.monotonic() + 30
            while pf.receive(status)['Recognition']['workspace_revision'] <= revision:
                if time.monotonic() >= deadline:
                    raise TimeoutError(f'no workspace change for refresh {i}')
            delta = brief(since)
            verify_delta(delta, since, target, message)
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
