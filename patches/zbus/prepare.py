"""Apply the RUSTSEC-2026-0724 fix to the last zbus 5 release used by AccessKit.

Remove this and the Cargo patch once a fixed 5.x lands or GPUI can take zbus
6.9.0. Track https://github.com/z-galaxy/zbus/issues/2264. Cargo treats the
patched tree as local source, so keep its upstream checksum here.
"""
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile

deps = Path(".deps").resolve()
name = "zbus-5.19.0"
archive = deps / f"{name}.crate"
source = deps / name
checksum = "5db4be7c075cb421e4b7ee645541604239bd243ba7c357511f4ff3a74b555907"
patch = Path(__file__).with_name("5.19.0.patch")

with tempfile.TemporaryDirectory(dir=deps) as temp:
    stage = Path(temp)
    tarball = archive
    if not archive.exists():
        tarball = stage / archive.name
        subprocess.run([
            "curl", "-q", "--fail", "--max-time", "90", "--retry", "3", "--output", tarball,
            f"https://static.crates.io/crates/zbus/{archive.name}",
        ], check=True)
    data = tarball.read_bytes()
    if hashlib.sha256(data).hexdigest() != checksum:
        raise SystemExit(f"{tarball} does not match the crates.io checksum")
    if tarball != archive:
        tarball.replace(archive)
    subprocess.run(["tar", "-xzf", "-", "-C", stage], input=data, check=True)
    staged = stage / name
    # Worktrees can share .deps via a symlink. Apply inside the unpacked crate
    # without discovering either the worktree or the checkout that owns .deps.
    subprocess.run(["git", "apply"], cwd=staged, input=patch.read_text().encode(),
                   env={**os.environ, "GIT_CEILING_DIRECTORIES": str(stage)}, check=True)
    if source.exists():
        if subprocess.run(["git", "diff", "--quiet", "--no-index", staged, source]).returncode:
            raise SystemExit(f"{source} differs from the patched source, refusing to replace it")
    else:
        staged.rename(source)
