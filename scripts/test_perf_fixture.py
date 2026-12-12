"""Run against a built host: python3 -I scripts/test_perf_fixture.py BIN_DIR.

No window or model is opened. Check fixture ownership and refresh evidence.
"""
import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


def load(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(filename))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


fixture = load('perf_fixture', 'perf-fixture.py')
gate = load('perf_gate', 'perf-gate.py')
refresh = load('perf_refresh', 'perf-refresh.py')
BINDIR = Path(sys.argv.pop(1)).resolve()


class RefreshTests(unittest.TestCase):
    def test_only_the_appended_reply_is_a_refresh(self):
        valid = dict(base=123, content={'s1': {'last_reply': '第 2 步'}}, gone=[])
        self.assertEqual(refresh.verify_delta(valid, 123, 's1', '第 2 步'), None)
        for change, received in [
            (dict(base=None), (None, {'s1': '第 2 步'}, [])),
            (dict(content={}), (123, {}, [])),
            (dict(content={'s2': {'last_reply': '第 2 步'}}), (123, {'s2': '第 2 步'}, [])),
            (dict(content={'s1': {'last_reply': '第 1 步'}}), (123, {'s1': '第 1 步'}, [])),
            (dict(gone=['s2']), (123, {'s1': '第 2 步'}, ['s2'])),
        ]:
            with self.assertRaises(RuntimeError) as error:
                refresh.verify_delta({**valid, **change}, 123, 's1', '第 2 步')
            self.assertEqual(str(error.exception),
                             f"wrong refresh: expected (123, {{'s1': '第 2 步'}}, []), got {received}")

    def test_hidden_history_is_present_but_never_sent(self):
        shape = dict(indexed=7000, stored=7000, old_stored=5000, bound=60, sent=2000, old_sent=0, refreshes=40)
        cost = dict(instructions=1200000000, rss_bytes=95 * 2**20, peak_rss_bytes=100 * 2**20)
        self.assertEqual(gate.refresh_cost({**shape, **cost}),
                         {'host-refresh-old': 30, 'host-refresh-old-rss': 100})
        for key in shape:
            changed = {**shape, key: shape[key] + 1}
            with self.assertRaises(ValueError) as error:
                gate.refresh_cost({**changed, **cost})
            self.assertEqual(str(error.exception), f'wrong OLD=5000 refresh fixture: {changed}')
        for invalid in [dict(instructions=-1), dict(rss_bytes=0), dict(peak_rss_bytes=90 * 2**20)]:
            with self.assertRaises(ValueError) as error:
                gate.refresh_cost({**shape, **cost, **invalid})
            self.assertEqual(str(error.exception), 'invalid host usage sample')

    def test_vm_still_gates_memory_and_a_missing_host_counter_does_not_disable_budgets(self):
        base = {'host-refresh-old': 20, 'host-refresh-old-rss': 100}
        def failures(instructions, rss, counted):
            values = {'host-refresh-old': instructions, 'host-refresh-old-rss': rss}
            with contextlib.redirect_stdout(io.StringIO()):
                return gate.refresh_failures(values, base, counted)

        self.assertEqual(failures(23, 115, True), [])
        rss_failure = 'host-refresh-old-rss: 115.01 MiB RSS, expected (0, 115.00]'
        self.assertEqual(failures(23.01, 115.01, True), [
            'host-refresh-old: 23.01 M instructions, expected (0, 23.00]', rss_failure])
        self.assertEqual(failures(0, 100, True), [
            'host-refresh-old: 0.00 M instructions, expected (0, 23.00]'])
        self.assertEqual(failures(0, 115, False), [])
        self.assertEqual(failures(0, 115.01, False), [rss_failure])


class CleanupTests(unittest.TestCase):
    def setUp(self):
        # Keep Unix socket names below the macOS limit, even in a long worktree path.
        self.temp = tempfile.TemporaryDirectory(prefix='perf-clean-', dir='/tmp')
        self.base = Path(self.temp.name)
        self.roots = []
        self.children = []
        self.real_popen = subprocess.Popen
        self.saved = {}

    def tearDown(self):
        for root in self.roots:
            fixture.stop(root)
        for child in self.children:
            if child.poll() is None:
                fixture.stop_tree(child.pid)
            child.wait(timeout=10)
        self.temp.cleanup()

    def root(self):
        root = self.base / str(len(self.roots))
        self.roots.append(root)
        return root

    def popen(self, *args, **kwargs):
        child = self.real_popen(*args, **kwargs)
        if kwargs.get('start_new_session'):
            self.children.append(child)
        return child

    def prepare(self, root):
        with patch.object(fixture.subprocess, 'Popen', self.popen), contextlib.redirect_stdout(io.StringIO()):
            fixture.prepare(root, BINDIR, 8, 4)
        state = json.loads((root / 'state.json').read_text())
        self.saved = {int(pid): row for pid, row in state['processes'].items()}
        return state

    def run_or_report(self, args, root, timeout):
        """Fail with the child's output and the tail of host.log, which tearDown deletes."""
        r = subprocess.run(args, capture_output=True, text=True, errors='replace', timeout=timeout)
        if r.returncode:
            log = root / 'host.log'
            tail = ''.join(log.read_text(errors='replace').splitlines(True)[-200:]) if log.exists() else '(none)\n'
            self.fail(f'{args} exited {r.returncode}\n--- stdout ---\n{r.stdout}\n--- stderr ---\n{r.stderr}'
                      f'\n--- {log} (last 200 lines) ---\n{tail}')

    def assert_gone(self, saved):
        current = fixture.processes()
        alive = [pid for pid, row in saved.items()
                 if pid in current and current[pid][3] == row[3] and 'Z' not in current[pid][2]]
        self.assertEqual(alive, [], f'fixture processes still alive: {alive}')

    def test_normal_stop_reaps_shells_and_sleep_children(self):
        root = self.root()
        self.prepare(root)
        self.assertGreaterEqual(len(self.saved), 5)
        fixture.stop(root)
        self.assert_gone(self.saved)
        self.assertFalse((root / 'state.json').exists())
        fixture.stop(root)  # a caller's finally can repeat cleanup

    def test_refresh_replaces_the_same_build_and_stop_reaps_both_generations(self):
        root = self.root()
        previous = self.prepare(root)
        new = refresh.takeover(root, BINDIR)
        self.children.append(new)
        current = fixture.processes()
        state = json.loads((root / 'state.json').read_text())
        expected = {**previous, 'host': new.pid,
                    'processes': {**previous['processes'], str(new.pid): list(current[new.pid])}}
        # Scheduling state can vary between process table reads; the identity cannot.
        def identities(record):
            return {**record, 'processes': {pid: (parent, group, started)
                    for pid, (parent, group, _, started) in record['processes'].items()}}
        self.assertEqual(identities(state), identities(expected))
        fixture.stop(root)
        self.assert_gone({int(pid): row for pid, row in expected['processes'].items()})

    def test_cli_prepare_and_stop_use_the_explicit_run_directory(self):
        root = self.root()
        command = [sys.executable, '-I', str(Path(__file__).with_name('perf-fixture.py'))]
        self.run_or_report(command + ['prepare', str(root), str(BINDIR), '8', '4'], root, timeout=30)
        state = json.loads((root / 'state.json').read_text())
        saved = {int(pid): row for pid, row in state['processes'].items()}
        subprocess.run(command + ['stop', str(root)], check=True, timeout=15)
        self.assert_gone(saved)

    def test_two_preparations_do_not_overwrite_or_stop_each_other(self):
        first, second = self.root(), self.root()
        legacy = self.base / 'Library/Caches/MooringPerf/state.json'
        legacy.parent.mkdir(parents=True)
        legacy.write_text(json.dumps({'host': os.getpid()}))
        with patch.dict(os.environ, {'HOME': str(self.base)}):
            self.prepare(first)
            saved_first = self.saved
            self.prepare(second)
            saved_second = self.saved
        fixture.stop(first)
        self.assert_gone(saved_first)
        terminals = fixture.rpc(second, 'Workspace')['Workspace']['terminals']
        self.assertEqual(len(terminals), 4)
        current = fixture.processes()
        self.assertTrue(all(t['pid'] in current and 'Z' not in current[t['pid']][2] for t in terminals))
        fixture.stop(second)
        self.assert_gone(saved_second)
        self.assertEqual(json.loads(legacy.read_text()), {'host': os.getpid()})

    def fail_during_launch(self, error):
        root = self.root()
        original = fixture.rpc
        saved = {}

        def fail(root, request):
            reply = original(root, request)
            if isinstance(request, dict) and request.get('Launch', {}).get('id') == 'p1':
                state = json.loads((root / 'state.json').read_text())
                saved.update(fixture.owned_processes(fixture.processes(), [state['host']]))
                error()
            return reply

        with patch.object(fixture, 'rpc', fail), patch.object(fixture.subprocess, 'Popen', self.popen):
            with self.assertRaises((RuntimeError, KeyboardInterrupt)):
                fixture.prepare(root, BINDIR, 8, 4)
        self.assertGreaterEqual(len(saved), 3)
        self.assert_gone(saved)
        self.assertFalse((root / 'state.json').exists())

    def test_failed_prepare_cleans_the_already_launched_terminals(self):
        def fail():
            raise RuntimeError('injected failure after the second terminal')
        self.fail_during_launch(fail)

    def test_sigterm_during_prepare_cleans_the_already_launched_terminals(self):
        old = signal.signal(signal.SIGTERM, fixture.interrupted)
        try:
            self.fail_during_launch(lambda: os.kill(os.getpid(), signal.SIGTERM))
        finally:
            signal.signal(signal.SIGTERM, old)

    def test_stop_after_host_exit_still_reaps_surviving_terminals(self):
        root = self.root()
        original = fixture.rpc

        def survive_hangup(root, request):
            if isinstance(request, dict) and 'Launch' in request:
                request['Launch']['argv'][2] = "trap '' HUP; while :; do sleep 3600; done"
            return original(root, request)

        with patch.object(fixture, 'rpc', survive_hangup):
            state = self.prepare(root)
        os.kill(state['host'], signal.SIGTERM)
        self.children[-1].wait(timeout=10)
        current = fixture.processes()
        self.assertTrue(any(p != state['host'] and p in current and 'Z' not in current[p][2]
                            for p in self.saved), 'case must leave live children after the host exits')
        fixture.stop(root)
        self.assert_gone(self.saved)

    def test_stop_does_not_signal_a_pid_with_a_different_start_time(self):
        root = self.root()
        self.prepare(root)
        state_file = root / 'state.json'
        state = json.loads(state_file.read_text())
        original = state_file.read_text()
        state['processes'] = {str(os.getpid()): [os.getppid(), os.getpgrp(), 'S', 'not this process']}
        state_file.write_text(json.dumps(state))
        try:
            with patch.object(fixture.os, 'killpg', side_effect=AssertionError('signalled a reused PID')):
                fixture.stop(root)
        finally:
            state_file.write_text(original)
        fixture.stop(root)
        self.assert_gone(self.saved)

    def gate_failure(self, phase):
        original_run = subprocess.run
        saved = {}

        def run(args, **kwargs):
            if args[:len(gate.FIXTURE)] != gate.FIXTURE:
                return original_run(args, **kwargs)
            command, root = args[len(gate.FIXTURE):len(gate.FIXTURE) + 2]
            root = Path(root)
            if root not in self.roots:
                self.roots.append(root)
            if command == 'prepare':
                self.prepare(root)
                saved.update(self.saved)
                if phase == 'prepare':
                    raise subprocess.CalledProcessError(1, args)
            elif command == 'probe':
                raise subprocess.TimeoutExpired(args, 600)
            elif command == 'stop':
                fixture.stop(root)
            return subprocess.CompletedProcess(args, 0, stdout='')

        with patch.object(gate, 'LOCK', self.base / 'gate.lock'), patch.object(gate.subprocess, 'run', run):
            with self.assertRaises((subprocess.CalledProcessError, subprocess.TimeoutExpired)):
                gate.probe(BINDIR, self.base / 'out', 'frames-pane', False)
        self.assertGreaterEqual(len(saved), 5)
        self.assert_gone(saved)

    def test_gate_cleans_up_when_prepare_reports_failure(self):
        self.gate_failure('prepare')

    def test_gate_cleans_up_when_probe_times_out(self):
        self.gate_failure('probe')

    def test_gate_cleans_up_when_coverage_is_interrupted(self):
        original_run = subprocess.run

        def run(args, **kwargs):
            if args[:len(gate.FIXTURE)] != gate.FIXTURE:
                return original_run(args, **kwargs)
            command, root = args[len(gate.FIXTURE):len(gate.FIXTURE) + 2]
            root = Path(root)
            if command == 'coverage':
                self.roots.append(root)
                self.prepare(root)
                raise KeyboardInterrupt
            self.assertEqual(command, 'stop')
            fixture.stop(root)

        with patch.object(gate.subprocess, 'run', run):
            with self.assertRaises(KeyboardInterrupt):
                gate.coverage_probe(BINDIR, self.base / 'out')
        self.assertGreaterEqual(len(self.saved), 5)
        self.assert_gone(self.saved)

    def test_stop_tree_tolerates_group_becoming_zombie_after_snapshot(self):
        dying = self.popen(['/bin/sh', '-c', 'sleep 0.15'], start_new_session=True)
        staying = self.popen(['/bin/sh', '-c', 'sleep 3600'], start_new_session=True)
        initial = fixture.processes()
        recorded = {p: initial[p] for p in (dying.pid, staying.pid)}
        calls = 0
        real_processes = fixture.processes

        def snapshot_then_zombie():
            nonlocal calls
            calls += 1
            table = real_processes()
            if calls == 2:
                # Let `dying` finish into an unreaped zombie before killpg runs on its group.
                for _ in range(30):
                    if 'Z' in real_processes().get(dying.pid, ('', '', 'Z'))[2]:
                        break
                    fixture.time.sleep(0.02)
            return table

        with patch.object(fixture, 'processes', snapshot_then_zombie):
            fixture.stop_tree(staying.pid, recorded)
        self.assert_gone(recorded)


if __name__ == '__main__':
    unittest.main()
