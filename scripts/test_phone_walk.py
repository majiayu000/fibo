"""python3 -I scripts/test_phone_walk.py — no phone, no host: fibo and adb are faked."""
import contextlib
import importlib.util
import io
import json
import subprocess
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from threading import Barrier
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("phone_walk", Path(__file__).with_name("phone-walk.py"))
walk = importlib.util.module_from_spec(spec)
spec.loader.exec_module(walk)


class StoppedRun(unittest.TestCase):
    def setUp(self):
        self.pages = Path(tempfile.mkdtemp())
        self.run = self.pages / "2026-11-18-phone-walk-2"
        self.run.mkdir()
        self.test_dir = Path(tempfile.mkdtemp(prefix="phone-walk-"))
        (self.run / "results.json").write_text(json.dumps({
            "items": {}, "tests": [{"dir": str(self.test_dir), "terminal": "t-claude"},
                                   {"dir": str(self.test_dir), "terminal": "t-codex", "codex": True}]}))
        self.lock = self.pages / ".phone-walk-lock"
        self.lock.write_text(f"someone-else\n{self.run}\n")
        self.closed = []
        home = Path(tempfile.mkdtemp())
        patches = [patch.object(walk.Path, "home", classmethod(lambda cls: home)),patch.object(walk, "LOCK", self.lock), patch.object(walk, "PAGES", self.pages),
                   patch.object(walk, "fibo", lambda: "fibo"),
                   patch.object(walk, "forget_codex_trust", lambda dirs: None),
                   patch.object(walk.subprocess, "run", self.fake_run)]
        for p in patches:
            p.start()
            self.addCleanup(p.stop)

    def fake_run(self, cmd, **kw):
        if cmd[:3] == ["fibo", "list", "--json"]:
            out = json.dumps([{"id": "t-claude", "cwd": str(self.test_dir)},
                              {"id": "t-codex", "cwd": str(self.test_dir)},
                              {"id": "mine", "cwd": "/Users/me/code"}])
            return subprocess.CompletedProcess(cmd, 0, out, "")
        if cmd[:2] == ["fibo", "close"]:
            self.closed.append(cmd[2])
        return subprocess.CompletedProcess(cmd, 0, "", "")

    def test_the_lock_names_a_run_that_never_tore_down(self):
        self.assertEqual(walk.unfinished(), str(self.run))
        self.lock.unlink()
        self.assertIsNone(walk.unfinished())

    def test_tearing_down_a_stopped_run_closes_only_its_terminals_once(self):
        with contextlib.redirect_stdout(io.StringIO()) as out:
            walk.teardown(str(self.run))
        self.assertEqual(sorted(self.closed), ["t-claude", "t-codex"])
        self.assertFalse(self.test_dir.exists())
        self.assertIn("删了 1 个测试目录", out.getvalue(), "both sessions share one dir")
        self.assertFalse(self.lock.exists(), "the lock named this run, so it goes with it")
        self.assertIn("torn_down", json.loads((self.run / "results.json").read_text()))
        walk.teardown(str(self.run))
        self.assertEqual(len(self.closed), 2, "a second teardown closes nothing")

    def test_a_lock_on_another_run_stays(self):
        other = self.pages / "other-run"
        other.mkdir()
        self.lock.write_text(f"someone-else\n{other}\n")
        walk.teardown(str(self.run))
        self.assertTrue(self.lock.exists())

    def test_a_lock_for_the_same_owner_but_a_different_run_stays(self):
        other = self.pages / "other-run"
        other.mkdir()
        self.lock.write_text(f"{walk.WHO}\n{other}\n")
        walk.teardown(str(self.run))
        self.assertEqual(self.lock.read_text(), f"{walk.WHO}\n{other}\n")


class PhoneTarget(unittest.TestCase):
    def setUp(self):
        self.pages = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.addCleanup(walk.run_dir.cache_clear)
        self.current = self.pages / ".current"
        self.lock = self.pages / ".lock"
        self.home = self.pages / "home"
        self.run = self.pages / "old-walk"
        self.results = self.run / "results.json"
        self.connected = {"phone-a": "device"}
        self.calls = []
        self.replace_on_focus = False
        self.app_installed = True
        self.package_barrier = None
        self.ui_label = "目标"
        self.screen_marker = ""
        for key, value in {
            "PAGES": self.pages, "CURRENT": self.current, "LOCK": self.lock,
            "WHO": "test", "ADB": "adb", "SERIAL": "",
        }.items():
            self.enterContext(patch.object(walk, key, value))
        self.enterContext(patch.object(walk.Path, "home", lambda: self.home))
        self.enterContext(patch.object(walk, "fibo", return_value="fibo"))
        self.enterContext(patch.object(walk, "app_head", return_value="test"))
        self.enterContext(patch.object(walk.time, "sleep"))
        self.enterContext(patch.object(walk.subprocess, "run", self.fake_run))

    def fake_run(self, cmd, **kwargs):
        if cmd == ["fibo", "list", "--json"]:
            return subprocess.CompletedProcess(cmd, 0, "[]", "")
        if cmd == ["adb", "devices"]:
            rows = "".join(f"{serial}\t{status}\n" for serial, status in self.connected.items())
            return subprocess.CompletedProcess(cmd, 0, "List of devices attached\n" + rows, "")
        if cmd[:2] == ["adb", "-s"]:
            serial, args = cmd[2], cmd[3:]
            self.calls.append((serial, args))
            if self.connected.get(serial) != "device":
                raise subprocess.CalledProcessError(1, cmd)
            if args == ["shell", "dumpsys", "package", walk.PACKAGE]:
                if self.package_barrier is not None:
                    self.package_barrier.wait(timeout=5)
                output = ("lastUpdateTime=2026-12-02\n    versionCode=4 minSdk=24 targetSdk=36\n"
                          "    versionName=0.1.5\n") if self.app_installed else "Unable to find package\n"
            elif args == ["shell", "dumpsys", "window"]:
                output = f"mCurrentFocus={walk.PACKAGE}/.MainActivity"
                if self.replace_on_focus:
                    self.connected = {"phone-b": "device"}
            elif args[:2] == ["exec-out", "uiautomator"]:
                output = (f'<hierarchy marker="{self.screen_marker}">'
                          f'<node text="{self.ui_label}" content-desc="" bounds="[0,0][20,20]"/></hierarchy>')
            else:
                output = ""
            return subprocess.CompletedProcess(cmd, 0, output.encode(), b"")
        return subprocess.CompletedProcess(cmd, 0, "test\n", "")

    def active_run(self, **state):
        self.run.mkdir()
        self.results.write_text(json.dumps({"tests": [], **state}))
        self.current.write_text(str(self.run))
        self.lock.write_text(f"test\n{self.run}\n")

    def test_invalid_explicit_target_cannot_take_over_a_walk(self):
        self.active_run()
        before = sorted(self.pages.iterdir())
        with patch.object(walk, "SERIAL", "gone"), patch.object(walk, "teardown") as teardown:
            with self.assertRaises((SystemExit, subprocess.CalledProcessError)):
                walk.main(["start"])
        self.assertEqual(self.current.read_text(), str(self.run))
        self.assertEqual(self.lock.read_text(), f"test\n{self.run}\n")
        self.assertEqual(sorted(self.pages.iterdir()), before)
        teardown.assert_not_called()

    def test_missing_app_cannot_create_a_walk(self):
        self.app_installed = False
        with contextlib.redirect_stdout(io.StringIO()), self.assertRaises(SystemExit):
            walk.main(["start"])
        self.assertEqual(list(self.pages.iterdir()), [])

    def test_start_persists_the_serial_selected_for_readiness(self):
        with contextlib.redirect_stdout(io.StringIO()):
            walk.main(["start"])
        run = Path(self.current.read_text())
        record = json.loads((run / "results.json").read_text())
        self.assertEqual(record["device_serial"], "phone-a")
        self.assertEqual(record["apk_version_name"], "0.1.5")
        self.assertEqual(record["apk_version_code"], "4")
        self.assertEqual(self.calls, [("phone-a", ["shell", "dumpsys", "package", walk.PACKAGE])])

    def test_start_cannot_take_over_a_fresh_walk_with_the_same_owner(self):
        self.active_run(device_serial="phone-a")
        with contextlib.redirect_stdout(io.StringIO()), self.assertRaisesRegex(SystemExit, "正在走查"):
            walk.main(["start"])
        self.assertEqual(self.current.read_text(), str(self.run))
        self.assertEqual(self.lock.read_text(), f"test\n{self.run}\n")
        self.assertNotIn("torn_down", json.loads(self.results.read_text()))

    def test_two_starts_competing_after_package_readiness_admit_one_run(self):
        self.package_barrier = Barrier(2)

        def start():
            try:
                walk.main(["start"])
            except SystemExit as error:
                return str(error)
            return "started"

        with contextlib.redirect_stdout(io.StringIO()), ThreadPoolExecutor(max_workers=2) as pool:
            outcomes = list(pool.map(lambda _: start(), range(2)))
        self.assertEqual(outcomes.count("started"), 1, outcomes)
        self.assertTrue(any("正在走查" in outcome for outcome in outcomes), outcomes)
        run_dirs = [p for p in self.pages.iterdir() if p.is_dir()]
        self.assertEqual(len(run_dirs), 1)
        self.assertEqual(self.current.read_text(), str(run_dirs[0]))
        self.assertEqual(self.lock.read_text(), f"test\n{run_dirs[0]}\n")
        self.assertNotIn("torn_down", json.loads((run_dirs[0] / "results.json").read_text()))

    def test_a_forced_start_can_take_over_and_finish_the_old_walk(self):
        self.active_run(device_serial="phone-a")
        with (
            patch.object(walk.sys, "argv", ["phone-walk.py", "start", "--force"]),
            contextlib.redirect_stdout(io.StringIO()),
        ):
            walk.main(["start"])
        self.assertIn("torn_down", json.loads(self.results.read_text()))
        new = Path(self.current.read_text())
        self.assertNotEqual(new, self.run)
        self.assertEqual(self.lock.read_text(), f"test\n{new}\n")

    def test_start_can_finish_a_stale_walk_saved_before_device_binding(self):
        self.active_run()
        later = self.results.stat().st_mtime + walk.STALE_S + 1
        with patch.object(walk.time, "time", return_value=later), contextlib.redirect_stdout(io.StringIO()):
            walk.main(["start"])
        self.assertIn("torn_down", json.loads(self.results.read_text()))
        new = Path(self.current.read_text())
        self.assertNotEqual(new, self.run)
        self.assertEqual(json.loads((new / "results.json").read_text())["device_serial"], "phone-a")

    def test_explicit_teardown_can_finish_its_own_walk(self):
        self.active_run(device_serial="phone-a")
        with contextlib.redirect_stdout(io.StringIO()):
            walk.main(["teardown", str(self.run)])
        self.assertIn("torn_down", json.loads(self.results.read_text()))
        self.assertFalse(self.lock.exists())

    def test_explicit_teardown_cannot_take_another_owners_fresh_walk_by_path_alias(self):
        self.active_run(device_serial="phone-a")
        self.lock.write_text(f"other\n{self.run}\n")
        with self.assertRaisesRegex(SystemExit, "还有人在走"):
            walk.main(["teardown", str(self.run) + "/"])
        self.assertEqual(self.lock.read_text(), f"other\n{self.run}\n")
        self.assertNotIn("torn_down", json.loads(self.results.read_text()))

    def test_tap_cannot_jump_to_the_only_other_connected_phone(self):
        self.active_run(device_serial="phone-a")
        self.replace_on_focus = True
        try:
            walk.main(["tap", "目标"])
        except (SystemExit, subprocess.CalledProcessError):
            pass
        self.assertTrue(self.calls)
        self.assertEqual({serial for serial, _ in self.calls}, {"phone-a"}, self.calls)
        self.assertFalse(any(args[:3] == ["shell", "input", "tap"] for _, args in self.calls))

    def test_explicit_serial_cannot_override_an_existing_walk(self):
        self.active_run(device_serial="phone-a")
        self.connected["phone-b"] = "device"
        with patch.object(walk, "SERIAL", "phone-b"), self.assertRaises(SystemExit):
            walk.main(["tap", "目标"])
        self.assertEqual(self.calls, [])

    def test_unbound_old_walk_does_not_remove_a_photo_from_a_guessed_phone(self):
        photo = "/sdcard/Pictures/phone-walk-1.png"
        self.active_run(pushed=[photo])
        with contextlib.redirect_stdout(io.StringIO()):
            walk.main(["teardown"])
        self.assertEqual(self.calls, [])
        self.assertEqual(json.loads(self.results.read_text())["pushed"], [photo])
        self.assertIn("torn_down", json.loads(self.results.read_text()))

    def test_teardown_cannot_override_the_photo_device(self):
        photo = "/sdcard/Pictures/phone-walk-1.png"
        self.active_run(device_serial="phone-a", pushed=[photo])
        self.connected["phone-b"] = "device"
        with patch.object(walk, "SERIAL", "phone-b"), contextlib.redirect_stdout(io.StringIO()):
            walk.main(["teardown"])
        self.assertEqual(self.calls, [])
        self.assertEqual(json.loads(self.results.read_text())["pushed"], [photo])
        self.assertIn("torn_down", json.loads(self.results.read_text()))

    def test_photo_cleanup_can_retry_the_original_phone_after_host_cleanup(self):
        photo = "/sdcard/Pictures/phone-walk-1.png"
        self.active_run(device_serial="phone-a", pushed=[photo])
        self.connected = {"phone-b": "device"}
        with contextlib.redirect_stdout(io.StringIO()):
            walk.main(["teardown"])
        self.assertTrue(self.calls)
        self.assertEqual({serial for serial, _ in self.calls}, {"phone-a"})
        self.assertEqual(json.loads(self.results.read_text())["pushed"], [photo])
        self.assertIn("torn_down", json.loads(self.results.read_text()))

        self.connected["phone-a"] = "device"
        self.calls.clear()
        with contextlib.redirect_stdout(io.StringIO()):
            walk.main(["teardown"])
        self.assertEqual(self.calls[0], ("phone-a", ["shell", "rm", "-f", photo]))
        self.assertEqual(json.loads(self.results.read_text())["pushed"], [])

    def test_tap_never_sends_the_matched_remove_button(self):
        self.active_run(device_serial="phone-a")
        for label, query, options in (("移除", "除", ["--contains"]), ("Remove", "Remove", [])):
            with self.subTest(label=label):
                self.calls.clear()
                self.ui_label = label
                with self.assertRaises(SystemExit):
                    walk.main(["tap", query, *options])
                self.assertFalse(any(args[:3] == ["shell", "input", "tap"] for _, args in self.calls))

    def test_tap_allows_offline_computer_navigation_in_both_languages(self):
        self.active_run(device_serial="phone-a")
        for name, prefix in (("查看或移除", "1 台电脑离线, "), ("View or remove", "1 computer offline, ")):
            for extra in ("", prefix):
                with self.subTest(label=extra + name):
                    self.ui_label = extra + name
                    self.calls.clear()
                    options = ["--contains"] if extra else []
                    walk.main(["tap", name, *options])
                    self.assertEqual(self.calls[-1], ("phone-a", ["shell", "input", "tap", "10", "10"]))

    def test_tap_checks_existing_forbidden_labels_even_after_partial_search(self):
        self.active_run(device_serial="phone-a")
        for label in ("以后都允许", "换机器码", "重新扫码"):
            with self.subTest(label=label):
                self.calls.clear()
                self.ui_label = label
                with self.assertRaises(SystemExit):
                    walk.main(["tap", label[-2:], "--contains"])
                self.assertFalse(any(args[:3] == ["shell", "input", "tap"] for _, args in self.calls))

    def test_tap_still_requires_test_marker_for_normal_guarded_buttons(self):
        self.active_run(device_serial="phone-a")
        self.ui_label = "发送"
        with self.assertRaises(SystemExit):
            walk.main(["tap", "发送"])
        self.assertFalse(any(args[:3] == ["shell", "input", "tap"] for _, args in self.calls))
        self.screen_marker = walk.MARKER
        walk.main(["tap", "发送"])
        self.assertEqual(self.calls[-1], ("phone-a", ["shell", "input", "tap", "10", "10"]))


class ReportProvenance(unittest.TestCase):
    def test_report_keeps_the_local_receipt_separate_from_the_running_desktop(self):
        legacy = {"started": "fixture", "origin_main": "18bc59a8", "app": "1234567",
                  "apk_installed": "2026-12-02", "items": {}}
        for apk, expected in (({}, "手机包版本 未记录"),
                              ({"apk_version_name": "0.1.5", "apk_version_code": "4"},
                               "手机包版本 0.1.5（构建 4）")):
            with self.subTest(apk=apk), patch.object(walk, "state", return_value={**legacy, **apk}), \
                    patch.object(walk, "run_dir", return_value=Path("/unused")), \
                    patch.object(Path, "write_text", autospec=True) as write, \
                    contextlib.redirect_stdout(io.StringIO()):
                walk.report()
                report = write.call_args.args[1]
                self.assertIn("电脑本地打包回执 1234567（运行版本待核）", report)
                self.assertIn(expected, report)


if __name__ == "__main__":
    unittest.main()
