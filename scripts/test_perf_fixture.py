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
import time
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
    def test_initial_reply_has_only_the_visible_cards_and_original_row_order(self):
        target = dict(id='s1', cli_session_id='perf-1', updated=10)
        later = dict(id='s2', cli_session_id='perf-2', updated=8)
        visible = [('s1', 'perf-1'), ('s2', 'perf-2')]
        full = dict(base=None, sessions=[target, later], content={'s2': {}, 's1': {}}, order=None, gone=[])
        self.assertEqual(refresh.verify_first(full, visible), target)
        for extra in [{'s1': {}, 's2': {}, 'old-0': {}}, {'s1': {}, 'old-0': {}}, {'s2': {}}]:
            with self.assertRaises(RuntimeError) as error:
                refresh.verify_first({**full, 'content': extra}, visible)
            self.assertEqual(str(error.exception), 'initial cards do not match the visible session IDs')
        for invalid in [dict(sessions=[later, target]), dict(sessions=[target, target]),
                        dict(order=['s1', 'old-0']), dict(gone=['s2']), dict(base=123)]:
            with self.assertRaises(RuntimeError) as error:
                refresh.verify_first({**full, **invalid}, visible)
            self.assertEqual(str(error.exception), 'initial sessions do not match the visible fixture in store order')

    def test_refresh_sends_only_a_changed_row_and_never_reorders_or_replays_the_list(self):
        target = dict(id='s1', cli_session_id='perf-1', updated=10, current=True)
        changed = {**target, 'updated': 11}
        hidden = dict(id='old-0', cli_session_id='perf-old-0', updated=1, current=False)
        visible = dict(id='s2', cli_session_id='perf-2', updated=8, current=True)
        self.assertEqual(refresh.verify_sessions(dict(sessions=[], order=None), target, 10), target)
        self.assertEqual(refresh.verify_sessions(dict(sessions=[changed], order=None), target, 11), changed)
        for rows, order, stamp in [
            ([hidden], None, 10), ([changed, hidden], None, 11), ([changed, visible], None, 11),
            ([target], None, 10), ([], None, 11), ([{**changed, 'current': False}], None, 11),
            ([changed], ['s1', 'old-0'], 11), ([], ['s1', 's2'], 10), ([], [], 10),
        ]:
            with self.assertRaises(RuntimeError) as error:
                refresh.verify_sessions(dict(sessions=rows, order=order), target, stamp)
            self.assertEqual(str(error.exception), 'refresh must send only changed target metadata and no reordered list')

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

    def test_real_host_instructions_are_checked_when_the_window_counter_is_missing(self):
        base = {'host-refresh-old': 22.39, 'host-refresh-old-rss': 87.97}
        cost = {'host-refresh-old': 100, 'host-refresh-old-rss': 80}
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(gate.refresh_failures(cost, base, False), [
                'host-refresh-old: 100.00 M instructions, expected (0, 25.75]'])
            self.assertEqual(gate.refresh_failures(cost, base, False, force_no_counter=True), [])
            self.assertEqual(gate.refresh_failures({**cost, 'host-refresh-old': 0}, base, False), [])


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

    def test_brief_all_refresh_with_subagents_sends_only_changed_fields(self):
        root = self.root()
        replies = []
        receive = refresh.pf.receive

        def record(stream):
            reply = receive(stream)
            if 'WorkspaceDelta' in reply:
                replies.append(reply['WorkspaceDelta'])
            return reply

        with gate.wait_for_other_gates(), patch.dict(os.environ, OLD='0', SUB='2'):
            # Only log appends should publish changes here, not terminals starting up.
            with contextlib.redirect_stdout(io.StringIO()):
                host = fixture.prepare(root, BINDIR, 8, 0)
            self.children.append(host)
            with patch.object(refresh.pf, 'receive', record):
                refresh.measure(root, host, 2, method='BriefAll')

        first, one, two = replies
        parents = {s['cli_session_id']: first['content'][s['id']]['parent'] for s in first['sessions']
                   if s['cli_session_id'].startswith('perf-sub-')}
        self.assertEqual(parents, {'perf-sub-0': 'perf-0', 'perf-sub-1': 'perf-1'})
        self.assertNotIn('fields', first)
        self.assertIn('tabs', first['rest'])
        revision = first['rest']['revision']
        for delta in (one, two):
            self.assertIs(delta.get('fields'), True)
            self.assertEqual(delta['rest'].keys(), {'revision'})
            self.assertGreater(delta['rest']['revision'], revision)
            revision = delta['rest']['revision']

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
        # Else the memory it is about to be judged by swings with the allocator's cache.
        started = subprocess.check_output(['ps', '-Eww', '-o', 'command=', '-p', str(new.pid)], text=True)
        self.assertIn(' MallocLargeCache=0', started)
        fixture.stop(root)
        self.assert_gone({int(pid): row for pid, row in expected['processes'].items()})

    def test_refresh_parent_lost_before_recording_cannot_orphan_a_replacement(self):
        root = self.root()
        previous = self.prepare(root)
        owner = self.children[-1]
        # Exit without running Python cleanup at the instant before the new
        # identity becomes visible to stop(). Only the pipe can stop the child.
        crash = """
import importlib.util, os, sys
from pathlib import Path
script, root, bindir = map(Path, sys.argv[1:])
spec = importlib.util.spec_from_file_location('refresh', script)
refresh = importlib.util.module_from_spec(spec)
spec.loader.exec_module(refresh)
def interrupt(source, target):
    if (source, target) != (root / 'state.next', root / 'state.json'):
        raise RuntimeError('unexpected files')
    os._exit(77)
Path.replace = interrupt
refresh.takeover(root, bindir)
"""
        runner = self.popen([sys.executable, '-I', '-c', crash, refresh.__file__, str(root), str(BINDIR)],
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        out, err = runner.communicate(timeout=20)
        self.assertEqual((runner.returncode, out, err), (77, b'', b''))
        pending = json.loads((root / 'state.next').read_text())
        pid = pending['host']
        entry = pending['processes'][str(pid)]
        saved = {pid: entry}
        try:
            self.assertEqual((entry[0], entry[1]), (runner.pid, pid))
            deadline = time.monotonic() + 5
            while time.monotonic() < deadline:
                row = fixture.processes().get(pid)
                if row is None or row[3] != entry[3] or 'Z' in row[2]:
                    break
                time.sleep(.05)
            self.assert_gone(saved)
            self.assertEqual((json.loads((root / 'state.json').read_text()), owner.poll()), (previous, None))
        finally:
            fixture.stop_tree(pid, saved)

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
