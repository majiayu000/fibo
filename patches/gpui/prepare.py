"""Compare GPUI with the pinned tree after bootstrap.sh's ordered patches."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

mode, rev, *patches = sys.argv[1:]
zed = Path(".deps/zed")
files = set()
inputs = hashlib.sha256(rev.encode())
for patch in patches:
    data = Path(patch).read_bytes()
    inputs.update(hashlib.sha256(data).digest())
    files.update(line[6:] for line in data.decode().splitlines() if line.startswith("+++ b/"))


def snapshot(root):
    return {name: hashlib.sha256((root / name).read_bytes()).hexdigest()
            for name in files if (root / name).is_file()}


def receipt(tree):
    return json.dumps([inputs.hexdigest(), tree], sort_keys=True).encode()


# Cache only a verified result, in this worktree. Always hash the actual sources:
# another worktree can change a shared .deps without changing its HEAD.
stamp = Path("target/gpui-patches.json")
current = snapshot(zed)
if stamp.is_file() and stamp.read_bytes() == receipt(current):
    sys.exit(0)

# A later patch can replace an earlier one's lines. Reconstruct the final files
# away from .deps, remembering any exact prefix that setup can safely extend.
pending = []
with tempfile.TemporaryDirectory() as temp:
    stage = Path(temp)
    # Export just the touched originals. Some files are created by the patches.
    originals = subprocess.check_output(
        ["git", "-C", zed, "ls-tree", "-r", "--name-only", rev, "--", *files], text=True
    ).splitlines()
    if originals:
        archive = subprocess.check_output(["git", "-C", zed, "archive", rev, "--", *originals])
        subprocess.run(["tar", "-xf", "-"], cwd=stage, input=archive, check=True)
    for i, patch in enumerate(patches):
        if mode == "setup" and snapshot(stage) == current:
            pending = patches[i:]
        subprocess.run(["git", "apply", patch], cwd=stage, check=True,
                       env={**os.environ, "GIT_CEILING_DIRECTORIES": str(stage.parent)})
    expected = snapshot(stage)

if pending and current != expected:
    subprocess.run(["git", "-C", zed, "apply", *pending], check=True)
    current = snapshot(zed)
if current != expected:
    changed = sorted(name for name in files if current.get(name) != expected.get(name))
    sys.exit(f"GPUI files differ from {rev[:8]} with Fibo patches in {zed}:\n  "
             + "\n  ".join(changed)
             + "\nRun ./bootstrap.sh in a fresh worktree without sharing .deps, "
               "then ./bootstrap.sh --check-gpui.")

stamp.parent.mkdir(exist_ok=True)
stamp.write_bytes(receipt(expected))
