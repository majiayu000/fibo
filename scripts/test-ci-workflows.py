#!/usr/bin/env python3
"""Replay the workflow's actual small programs with disposable data, never real secrets."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import textwrap
import unittest

ROOT = Path(__file__).resolve().parent.parent
OPENSSL = os.environ.get("OPENSSL", "openssl")


def inline_python(workflow, step):
    text = (ROOT / ".github/workflows" / workflow).read_text().split(f"- name: {step}", 1)[1]
    text = text.split("python3 -I - <<'", 1)[1]
    marker, text = text.split("'\n", 1)
    lines = []
    for line in text.splitlines():
        if line.strip() == marker:
            break
        lines.append(line)
    return textwrap.dedent("\n".join(lines))


def gpui_fixture(root, bootstrap):
    """Two patches replace the same line. Only their final result is correct."""
    zed = root / ".deps/zed"
    source = zed / "crates/gpui/src/window.rs"
    source.parent.mkdir(parents=True)
    source.write_text("base\n")
    subprocess.run(["git", "init", "-q", zed], check=True)
    subprocess.run(["git", "-C", zed, "add", "."], check=True)
    subprocess.run(["git", "-C", zed, "-c", "user.name=test", "-c", "user.email=test@example.org",
                    "commit", "-qm", "base"], check=True)
    rev = subprocess.check_output(["git", "-C", zed, "rev-parse", "HEAD"], text=True).strip()
    (root / "patches/gpui").mkdir(parents=True)
    shutil.copyfile(ROOT / "patches/gpui/prepare.py", root / "patches/gpui/prepare.py")
    for name, before, after in [("first", "base", "middle"), ("last", "middle", "final")]:
        (root / f"patches/gpui-{name}.patch").write_text(
            "--- a/crates/gpui/src/window.rs\n+++ b/crates/gpui/src/window.rs\n"
            f"@@ -1 +1 @@\n-{before}\n+{after}\n")
    bootstrap = re.sub(r"zed_rev=\w+", f"zed_rev={rev}", bootstrap)
    bootstrap = re.sub(r"^for name in .*; do$", "for name in first last; do", bootstrap, count=1, flags=re.M)
    return bootstrap, source


class WorkflowPrograms(unittest.TestCase):
    def run_python(self, source, cwd, **env):
        return subprocess.run(
            ["python3", "-I", "-c", source], cwd=cwd,
            env={**os.environ, **env}, capture_output=True, text=True,
        )

    def test_build_entries_patch_an_existing_ghostty_checkout(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            dep = root / ".deps/libghostty-rs"
            dep.mkdir(parents=True)
            (root / "scripts").mkdir()
            (root / "patches").mkdir()
            for script in ("run.sh", "scripts/guards.sh"):
                shutil.copyfile(ROOT / script, root / script)

            def git(*args):
                return subprocess.check_output(["git", "-C", dep, *args], text=True).strip()

            git("init", "-q")
            source = dep / "build.rs"
            source.write_text("old\n")
            git("add", "build.rs")
            git("-c", "user.name=test", "-c", "user.email=test@example.org", "commit", "-qm", "base")
            source.write_text("fixed\n")
            (root / "patches/libghostty-rerun-if-changed.patch").write_text(git("diff") + "\n")
            bootstrap, window = gpui_fixture(root, (ROOT / "bootstrap.sh").read_text())
            window.write_text("final\n")
            pin = re.search(r"checkout libghostty-rs \S+ (\w+)", bootstrap).group(1)
            (root / "bootstrap.sh").write_text(bootstrap.replace(pin, git("rev-parse", "HEAD")))

            # Stop at the first Cargo command, before a build or an app launch.
            cargo = root / "cargo"
            cargo.write_text("#!/bin/sh\nexit 42\n")
            cargo.chmod(0o755)
            def run(script, **env):
                return subprocess.run(
                    ["sh", script], cwd=root, capture_output=True, text=True,
                    env={**os.environ, "PATH": f"{root}:{os.environ['PATH']}", **env},
                ).returncode

            self.assertEqual(run("run.sh"), 1, "an older checkout needs the zbus patch")
            zbus = root / ".deps/zbus-5.19.0"
            zbus.mkdir()
            (zbus / "Cargo.toml").touch()
            for script in ("run.sh", "scripts/guards.sh"):
                source.write_text("old\n")
                self.assertEqual(run(script), 42)
                self.assertEqual(source.read_text(), "fixed\n")
                stamp = source.stat().st_mtime_ns
                self.assertEqual(run(script), 42)
                self.assertEqual(source.stat().st_mtime_ns, stamp)
                source.write_text("local change\n")
                self.assertNotIn(run(script), (0, 42))
                self.assertEqual(source.read_text(), "local change\n")

            source.write_text("fixed\n")
            window.write_text("middle\n")
            self.assertEqual(run("scripts/guards.sh"), 42)
            self.assertNotIn(run("run.sh"), (0, 42))
            self.assertEqual(window.read_text(), "middle\n")
            # Explicit setup can extend a known prefix. Stub unrelated downloads.
            (root / "patches/zbus").mkdir()
            (root / "patches/zbus/prepare.py").touch()
            self.assertEqual(run("bootstrap.sh", ZIG="true", GHOSTTY_ZIG_SYSTEM_DIR="unused"), 0)
            self.assertEqual(window.read_text(), "final\n")

            source.write_text("old\n")
            (root / "bootstrap.sh").write_text(bootstrap)
            self.assertNotIn(run("run.sh"), (0, 42))
            self.assertEqual(source.read_text(), "old\n")

    def test_gpui_check_uses_final_patch_contents_without_repairing_them(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            script = root / "bootstrap.sh"
            script.write_text((ROOT / "bootstrap.sh").read_text())

            def check():
                # A parent hook's Git variables must not redirect the dependency check.
                env = {**os.environ, "GIT_DIR": str(root / "outer.git"), "GIT_ALLOW_PROTOCOL": "file"}
                return subprocess.run(["sh", script, "--check-gpui"], cwd=root,
                                      capture_output=True, text=True, env=env)

            missing = check()
            self.assertNotEqual(missing.returncode, 0)
            self.assertIn("./bootstrap.sh", missing.stderr)
            self.assertFalse((root / ".deps").exists())
            bootstrap, window = gpui_fixture(root, script.read_text())
            script.write_text(bootstrap)
            window.write_text("final\n")
            for _ in range(2):
                result = check()
                self.assertEqual(result.returncode, 0, result.stderr)

            # Neither another revision nor a local edit can use the cached success.
            wrong_pin = "0" * 40
            script.write_text(re.sub(r"zed_rev=\w+", f"zed_rev={wrong_pin}", bootstrap))
            self.assertIn(wrong_pin, check().stderr)
            script.write_text(bootstrap)
            window.write_text("local\n")
            result = check()
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("crates/gpui/src/window.rs", result.stderr)
            self.assertIn("fresh worktree", result.stderr)
            self.assertEqual(window.read_text(), "local\n")

            window.write_text("final\n")
            patch = root / "patches/gpui-last.patch"
            patch.write_text(patch.read_text().replace("+final", "+new"))
            self.assertIn("crates/gpui/src/window.rs", check().stderr)
            self.assertEqual(window.read_text(), "final\n")

    def test_cached_retries_are_removed_even_when_first_run_passes(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "target").mkdir()
            old = root / "target/ci-test-retries.txt"
            old.write_text("stale failure from yesterday\n")
            cargo = root / "cargo"
            cargo.write_text("#!/bin/sh\nexit 0\n")
            cargo.chmod(0o755)
            result = subprocess.run(
                ["sh", str(ROOT / "ci-test.sh")], cwd=root,
                env={**os.environ, "PATH": f"{root}:{os.environ['PATH']}"},
                capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertFalse(old.exists(), "an all-green run must not upload old failures")

    def test_ci_test_forwards_custom_scope_and_defaults_to_workspace(self):
        for args, expected in [
            ([], "test --workspace --no-fail-fast"),
            (["-p", "fibo-host", "--tests"], "test -p fibo-host --tests --no-fail-fast"),
        ]:
            with self.subTest(args=args), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                seen = root / "seen"
                cargo = root / "cargo"
                cargo.write_text(f'#!/bin/sh\necho "$*" > "{seen}"\nexit 0\n')
                cargo.chmod(0o755)
                result = subprocess.run(
                    ["sh", str(ROOT / "ci-test.sh"), *args], cwd=root,
                    env={**os.environ, "PATH": f"{root}:{os.environ['PATH']}"},
                    capture_output=True, text=True,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(seen.read_text().strip(), expected)

    def test_linux_host_job_cannot_retry_away_an_aborted_test_binary(self):
        workflow = (ROOT / ".github/workflows/platform-linux.yml").read_text()
        step = workflow.split("- name: Cargo test\n        run: |\n", 1)[1]
        program = textwrap.dedent(step.split("\n      - ", 1)[0])
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            shutil.copyfile(ROOT / "ci-test.sh", root / "ci-test.sh")
            cargo = root / "cargo"
            cargo.write_text("""#!/bin/sh
case "$*" in
  *--exact*) exit 0 ;;
  *'-p fibo-host'*) cat <<'LOG'
     Running tests/managed_session.rs (managed_session)
test launches_terminal ... FAILED
     Running tests/other.rs (other)
error: test failed, to rerun pass `--test other`
Caused by:
  process didn't exit successfully: other (signal: 6, SIGABRT: process abort signal)
error: 2 targets failed:
    `--test managed_session`
    `--test other`
LOG
    exit 101 ;;
esac
""")
            cargo.chmod(0o755)
            result = subprocess.run(
                ["sh", "-e", "-c", program], cwd=root,
                env={**os.environ, "PATH": f"{root}:{os.environ['PATH']}"},
                capture_output=True, text=True,
            )
            self.assertIn("SIGABRT", result.stdout)
            self.assertEqual(result.returncode, 101, result.stdout)

    def test_signer_matches_rfc8032_and_rejects_an_untrusted_key(self):
        # RFC 8032 section 7.1, TEST 2. Public test data, never a publisher key.
        seed = "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb"
        public = "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c"
        signature = (
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da"
            "085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"
        )
        source = inline_python("sign-catalog.yml", "Sign the exact index bytes with the runner's OpenSSL")
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            market = root / "crates/fibo-core/src/market.rs"
            market.parent.mkdir(parents=True)
            market.write_text(f'pub const OFFICIAL_KEYS: [&str; 1] = ["{public}"];')
            catalog = root / "catalog"
            catalog.mkdir()
            (catalog / "index.json").write_bytes(b"\x72")
            # Neither a repository module nor an artifact executable may run in the signer.
            (root / "json.py").write_text('raise RuntimeError("repository code ran")')
            binary = catalog / "fibo"
            binary.write_text('#!/bin/sh\ntouch SIGNER_EXECUTED_BUILD\n')
            binary.chmod(0o755)
            bindir = root / "bin"
            bindir.mkdir()
            (bindir / "openssl").symlink_to(shutil.which(OPENSSL) or OPENSSL)
            env = dict(RUNNER_TEMP=str(root), PUBLISHER_KEY=json.dumps(dict(publisher="测试", secret=seed)),
                       PATH=f"{bindir}:{os.environ['PATH']}")
            result = self.run_python(source, root, **env)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(json.loads((catalog / "index.sig").read_text()),
                             dict(alg="ed25519", publisher="测试", key=public, sig=signature))
            self.assertEqual((catalog / "index.json").read_bytes(), b"\x72")
            self.assertFalse((root / "SIGNER_EXECUTED_BUILD").exists())
            market.write_text('pub const OFFICIAL_KEYS: [&str; 1] = ["' + "00" * 32 + '"];')
            result = self.run_python(source, root, **env)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("not one of this app's official keys", result.stderr)

    def test_publisher_refuses_any_other_staged_path(self):
        source = inline_python("sign-catalog.yml", "Publish only the signed catalog files")
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            subprocess.run(["git", "init", "-q", str(root)], check=True)
            (root / "plugins").mkdir()
            (root / "plugins/index.json").write_text("{}")
            subprocess.run(["git", "add", "plugins/index.json"], cwd=root, check=True)
            self.assertEqual(self.run_python(source, root).returncode, 0)
            (root / "unrelated").write_text("do not publish")
            subprocess.run(["git", "add", "unrelated"], cwd=root, check=True)
            result = self.run_python(source, root)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("outside the catalog", result.stderr)

    def test_prose_filter_keeps_product_markdown_and_failed_diffs_in_checks(self):
        source = inline_python("ci.yml", "Select native builds for pull requests")
        # Substitute just the git transport: execute the unmodified selection/output logic.
        for event, paths, expected_native, expected_perf in [
            ("pull_request", ["docs/decisions/note.md", "README.md", "README_CN.md"], "false", "false"),
            ("pull_request", ["mobile/src/screens/Home.tsx"], "false", "false"),
            ("pull_request", ["mobile/src/screens/Home.tsx", "README_CN.md"], "false", "false"),
            ("pull_request", ["mobile/test/native/kept-words.ts", "docs/note.md"], "false", "false"),
            ("pull_request", ["mobile/src/ui/App.tsx", "crates/fibo-host/src/lib.rs"], "true", "true"),
            ("pull_request", ["mobile/tools/build-ios-device.sh"], "true", "false"),
            ("pull_request", ["mobile/src/unknown.swift"], "true", "false"),
            ("pull_request", ["mobile/package.json"], "true", "false"),
            ("push", ["mobile/src/ui/App.tsx"], "true", "true"),
            ("pull_request", ["crates/fibo-host/src/todo_skill.md"], "true", "true"),
            ("pull_request", ["docs/site/extra.js"], "true", "true"),
            ("pull_request", [], "true", "true"),
            ("push", ["README.md"], "true", "true"),
            ("workflow_dispatch", ["README.md"], "true", "true"),
        ]:
            with self.subTest(event=event, paths=paths), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                output = root / "out"
                injected = "import subprocess\nsubprocess.check_output = lambda _: " + repr("\0".join(paths).encode()) + "\n" + source
                result = self.run_python(injected, root, EVENT_NAME=event, GITHUB_OUTPUT=str(output))
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(output.read_text(), f"native={expected_native}\nwindow_perf={expected_perf}\n")

        with tempfile.TemporaryDirectory() as temp:
            output = Path(temp) / "out"
            result = self.run_python(source, temp, EVENT_NAME="pull_request", GITHUB_OUTPUT=str(output))
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse(output.exists(), "a failed git diff must never emit native=false")
        workflow = (ROOT / ".github/workflows/ci.yml").read_text()
        self.assertIn("if: ${{ !cancelled() && needs.changes.outputs.native != 'false' }}", workflow)
        self.assertIn("if: ${{ !cancelled() && needs.changes.outputs.window_perf != 'false' }}", workflow)
        self.assertNotIn("if: always() && needs.changes.outputs", workflow)
        self.assertIn("if: needs.changes.result != 'success'", workflow)
        self.assertIn("Workflow regressions or path selection failed", workflow)
        for name, expected_jobs in [("ci.yml", 6), ("sign-catalog.yml", 3)]:
            text = (ROOT / ".github/workflows" / name).read_text()
            self.assertEqual(text.count("timeout-minutes:"), expected_jobs, f"{name} must bound every job")

    def test_relay_job_leaves_other_loopback_addresses_alone(self):
        # GitHub's proxy holds 127.0.0.2:443 on some runners; a port published on every
        # address fails there (2026-12-23).
        step = (ROOT / ".github/workflows/ci.yml").read_text()
        step = step.split("- name: up.sh brings up a relay", 1)[1].split("- name:", 1)[0]
        before_start = step.split("sh packaging/relay/up.sh localhost", 1)[0]
        published = re.search(r"ports: !override \[(.*)\]", before_start).group(1)
        compose = (ROOT / "packaging/relay/compose.yaml").read_text()
        wanted = re.findall(r'"(\d+:\d+)"', re.search(r"ports: \[(.*)\]", compose).group(1))
        self.assertEqual(re.findall(r'"([^"]+)"', published), [f"127.0.0.1:{p}" for p in wanted])

    def test_ci_gates_on_all_four_cargo_deny_checks(self):
        workflow = (ROOT / ".github/workflows/ci.yml").read_text()
        self.assertIn("run: cargo deny check advisories sources licenses bans", workflow)
        self.assertNotIn("run: cargo deny check advisories sources\n", workflow)


class ActionPins(unittest.TestCase):
    # ff360fb pinned every action to a verified commit; workflows added after it went back
    # to moving tags, and nothing noticed. A tag can be moved to other code under the same name.
    def test_every_action_is_pinned_to_a_commit_with_its_version(self):
        pinned = re.compile(r"^[^@\s]+@[0-9a-f]{40} # v\S+$")
        loose = []
        for workflow in sorted((ROOT / ".github/workflows").glob("*.yml")):
            for number, line in enumerate(workflow.read_text().splitlines(), 1):
                found = re.match(r"^\s*(?:-\s+)?uses:\s*(.+?)\s*$", line)
                if not found or found[1].startswith(("./", "docker://")):
                    continue
                if not pinned.match(found[1]):
                    loose.append(f"{workflow.name}:{number}: {found[1]}")
        self.assertEqual(loose, [], "use <action>@<40-hex commit> # <version>")


if __name__ == "__main__":
    unittest.main()
