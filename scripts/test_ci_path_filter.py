"""python3 -I scripts/test_ci_path_filter.py: the Linux and Windows checks' path selection, with the
pattern lists their workflows really hold and git faked or in a throwaway repository."""
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

WORKFLOWS = Path(__file__).resolve().parent.parent / ".github/workflows"
SCRIPT = Path(__file__).with_name("ci-path-filter.py")
LINUX, WINDOWS = "platform-linux.yml", "platform-windows.yml"
# The ruleset `main requires CI` requires these by name.
CHECKS = {LINUX: "Shared crates on Linux", WINDOWS: "Shared crates on Windows"}
PHONE = "Phone app tests and typecheck"


def patterns(workflow):
    """The step's PATHS block, as its environment gets it."""
    lines = (WORKFLOWS / workflow).read_text().split("PATHS: |\n", 1)[1].splitlines()
    indent = " " * (len(lines[0]) - len(lines[0].lstrip()))
    block = []
    for line in lines:
        if not line.startswith(indent) or not line.strip():
            break
        block.append(line.strip() + "\n")
    return "".join(block)


def select(paths, event, changed=None, cwd=None):
    """Runs the unmodified script; `changed` stands in for just the git call."""
    source = SCRIPT.read_text()
    if changed is not None:
        fake = repr("\0".join(changed).encode())
        source = f"import subprocess\nsubprocess.check_output = lambda *a, **k: {fake}\n{source}"
    with tempfile.TemporaryDirectory() as temp:
        output = Path(temp) / "out"
        env = {**os.environ, "EVENT_NAME": event, "PATHS": paths, "GITHUB_OUTPUT": str(output)}
        result = subprocess.run(["python3", "-I", "-c", source], cwd=cwd or temp, env=env,
                                capture_output=True, text=True)
        return result, output.read_text() if output.exists() else None


class PathSelection(unittest.TestCase):
    def test_a_pull_request_runs_a_check_only_when_it_touches_that_checks_paths(self):
        for changed, linux, windows in [
            (["Cargo.toml"], True, True),
            (["crates/fibo-core/src/lib.rs"], True, True),
            (["crates/fibo-app/src/main.rs"], False, True),
            (["patches/zbus/5.19.0.patch"], True, False),
            (["mobile/src/remote/link.ts", "mobile/bun.lock"], True, False),
            (["mobile/src/ui/inbox.ts"], True, False),
            (["mobile/test/consistency.ts"], True, False),
            (["mobile/src/screens/Home.tsx"], True, False),
            (["mobile/src/one\ntwo/Home.tsx"], True, False),
            (["mobile/test/native/kept-words.ts"], True, False),
            (["mobile/test/phone-e2e.ts"], True, False),
            (["mobile/src/remote/fixture.json"], True, False),
            (["mobile/src/index.ts"], True, False),
            (["mobile/test/other.json"], False, False),
            (["mobile/tools/build-ios-device.sh"], False, False),
            # Another platform's implementation is not compiled there; `**/` also matches no folder.
            (["crates/fibo-platform/src/fs/windows.rs"], False, True),
            (["crates/fibo-platform/src/windows.rs"], False, True),
            (["crates/fibo-platform/src/fs/unix.rs"], True, False),
            (["crates/fibo-platform/src/system/linux.rs"], True, False),
            (["crates/fibo-platform/src/system/macos.rs"], False, False),
            (["docs/notes.md", "crates/fibo-platform/src/fs/windows.rs"], False, True),
            ([".github/workflows/platform-linux.yml"], True, False),
            # sign-catalog reports both checks as passed on its own pull requests for this reason.
            (["plugins/index.json", "plugins/index.sig"], False, False),
            ([], True, True),
        ]:
            for workflow, expected in [(LINUX, linux), (WINDOWS, windows)]:
                with self.subTest(workflow=workflow, changed=changed):
                    result, output = select(patterns(workflow), "pull_request", changed)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(output, f"run={str(expected).lower()}\n")

    def test_the_nightly_and_manual_runs_always_check(self):
        for event in ["schedule", "workflow_dispatch"]:
            with self.subTest(event=event):
                result, output = select(patterns(WINDOWS), event, ["docs/notes.md"])
                self.assertEqual((result.returncode, output), (0, "run=true\n"), result.stderr)

    def test_a_file_moved_out_of_a_covered_folder_counts(self):
        # git diff names only the new path of a rename unless told not to.
        with tempfile.TemporaryDirectory() as repo:
            env = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
                   "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t", "GIT_COMMITTER_NAME": "t",
                   "GIT_COMMITTER_EMAIL": "t@t"}

            def git(*args):
                subprocess.run(["git", *args], cwd=repo, env=env, check=True)

            git("init", "-q")
            (Path(repo) / "crates/fibo-core").mkdir(parents=True)
            (Path(repo) / "crates/fibo-core/notes.rs").write_text("// notes\n" * 20)
            git("add", "-A")
            git("commit", "-qm", "base")
            (Path(repo) / "docs").mkdir()
            git("mv", "crates/fibo-core/notes.rs", "docs/notes.md")
            git("commit", "-qm", "move")
            result, output = select(patterns(LINUX), "pull_request", cwd=repo)
            self.assertEqual((result.returncode, output), (0, "run=true\n"), result.stderr)

    def test_a_selection_that_cannot_tell_never_says_skip(self):
        # Not a repository: git diff fails.
        result, output = select(patterns(LINUX), "pull_request")
        self.assertNotEqual(result.returncode, 0)
        self.assertIsNone(output)
        result, output = select("crates/fibo-core/**\n!crates/fibo-core/src/[ab].rs\n", "pull_request", ["x"])
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("only ** and * are understood", result.stderr)
        self.assertIsNone(output)


class Wiring(unittest.TestCase):
    def test_every_pull_request_gets_both_required_checks(self):
        catalog = (WORKFLOWS / "sign-catalog.yml").read_text()
        for workflow, name in CHECKS.items():
            with self.subTest(workflow=workflow):
                text = (WORKFLOWS / workflow).read_text()
                triggers = text.split("\non:\n", 1)[1].split("\nconcurrency:", 1)[0]
                self.assertNotIn("paths:", triggers, "a workflow-level filter leaves the check pending")
                self.assertIn(f"    name: {name}\n", text)
                self.assertIn(f'"{name}"', catalog, "sign-catalog reports it under the same name")
                # A failed selection starts the check and fails it; a newer commit's cancel stops it.
                self.assertIn("if: ${{ !cancelled() && needs.changes.outputs.run != 'false' }}", text)
                self.assertIn("if: needs.changes.result != 'success'", text)

    def test_the_phone_check_reports_on_every_pull_request(self):
        """Required since 2026-12-23: it takes no path filter, and a dispatched run writes its result."""
        text = (WORKFLOWS / "ci.yml").read_text()
        triggers = text.split("\non:\n", 1)[1].split("\nconcurrency:", 1)[0]
        self.assertNotIn("paths", triggers)
        jobs = dict(zip(*[iter(re.split(r"(?m)^  ([\w-]+):\n", text.split("\njobs:\n", 1)[1])[1:])] * 2))
        self.assertIn(f"    name: {PHONE}\n", jobs["mobile"])
        self.assertNotRegex(jobs["mobile"], r"(?m)^    (if|needs):")
        self.assertNotIn("statuses: write", jobs["mobile"], "npm packages run in this job")
        self.assertIn("needs: mobile\n", jobs["mobile-status"])
        self.assertIn("if: github.event_name == 'workflow_dispatch'\n", jobs["mobile-status"])
        self.assertIn(f'context="{PHONE}"', jobs["mobile-status"])


if __name__ == "__main__":
    unittest.main()
