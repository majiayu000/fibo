"""python3 -I scripts/test_rework_pairs.py: exercise the CLI in a throwaway Git history."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().with_name("rework-pairs.py")


class ReworkPairs(unittest.TestCase):
    def setUp(self):
        repo = tempfile.TemporaryDirectory()
        self.addCleanup(repo.cleanup)
        self.root = Path(repo.name)
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        self.env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
                        GIT_AUTHOR_NAME="Fixture", GIT_AUTHOR_EMAIL="author@example.invalid",
                        GIT_COMMITTER_NAME="Fixture", GIT_COMMITTER_EMAIL="committer@example.invalid")
        self.git("init", "-q")

    def git(self, *args):
        subprocess.run(["git", *args], cwd=self.root, env=self.env, check=True, capture_output=True)

    def commit(self, hour, subject):
        date = f"2025-01-02T{hour:02}:00:00Z"
        self.env.update(GIT_AUTHOR_DATE=date, GIT_COMMITTER_DATE=date)
        self.git("add", ".")
        self.git("commit", "-qm", subject)

    def report(self, rev="HEAD"):
        return subprocess.run(
            [sys.executable, "-I", str(SCRIPT), "--since", "2025-01-01T00:00:00Z", "--rev", rev],
            cwd=self.root, env=self.env, capture_output=True, text=True,
        )

    def test_spaces_and_quoted_paths_are_counted_alongside_plain_paths(self):
        paths = ["plain.py", "two words.py", "中文.py", "说明 表.py"]
        for path in paths:
            (self.root / path).write_text("old = 1\nnext = 2\n")
        self.commit(1, "feat: add files")
        for path in paths:
            (self.root / path).write_text("old = 3\nnext = 4\n")
        self.commit(2, "fix: change files")
        result = self.report()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("1 fixes, 1 repair a recent commit", result.stdout)
        self.assertIn("8/8 fix: change files", result.stdout)

    def test_missing_revision_is_not_an_empty_report(self):
        (self.root / "source.py").write_text("x = 1\n")
        self.commit(1, "feat: add file")
        good = self.report()
        self.assertEqual(good.returncode, 0, good.stderr)
        self.assertIn("0 fixes", good.stdout)
        for rev in ("missing-branch", "source.py"):
            with self.subTest(rev=rev):
                missing = self.report(rev)
                self.assertNotEqual(missing.returncode, 0)
                self.assertIn(rev, missing.stderr)
                self.assertEqual(missing.stdout, "")

    def test_renamed_file_is_blamed_under_its_parent_path(self):
        before = self.root / "before move.py"
        after = self.root / "after move.py"
        before.write_text("first = 1\nsecond = 2\n" + "unchanged = 0\n" * 8)
        self.commit(1, "feat: add file")
        before.rename(after)
        after.write_text("first = 3\nsecond = 4\n" + "unchanged = 0\n" * 8)
        self.commit(2, "fix: change moved file")
        result = self.report()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("2/2 fix: change moved file", result.stdout)

    def test_short_display_ids_do_not_hide_a_match(self):
        self.git("config", "core.abbrev", "4")
        path = self.root / "plain.py"
        path.write_text("x = 1\ny = 2\n")
        self.commit(1, "feat: add file")
        path.write_text("x = 3\ny = 4\n")
        self.commit(2, "fix: change numbers")
        result = self.report()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("2/2 fix: change numbers", result.stdout)

    def test_root_fix_has_no_earlier_lines_to_blame(self):
        (self.root / "source.py").write_text("x = 1\n")
        self.commit(1, "fix: initial version")
        result = self.report()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("1 fixes, 0 repair a recent commit", result.stdout)


if __name__ == "__main__":
    unittest.main()
