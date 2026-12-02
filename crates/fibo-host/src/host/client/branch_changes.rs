//! Native comparison of committed Git trees, without reading the index or worktree.
use super::*;
use std::path::Path;

const GIT_WAIT: Duration = Duration::from_secs(10);
const PATCH_BYTES: usize = 128 * 1024;

pub(super) fn read(
    stream: &local::Stream,
    shared: &Shared,
    session: &str,
    base: &str,
    head: &str,
) -> io::Result<Reply> {
    let cwd = lock(shared)?
        .workspace
        .agent_sessions
        .iter()
        .find(|s| s.id == session)
        .map(|s| s.cwd.clone())
        .ok_or_else(|| io::Error::other(t!("会话不存在")))?;
    Ok(Reply::SessionBranchChanges(compare(
        stream,
        Path::new(&cwd),
        base,
        head,
    )?))
}

fn git(stream: &local::Stream, cwd: &Path, args: &[&str], keep: u64) -> io::Result<Vec<u8>> {
    let mut command = fibo_core::git::command(cwd);
    // Only the saved directory selects the repository. Disable object substitutions and
    // lazy remote fetches too, including on Git versions that lack GIT_NO_LAZY_FETCH.
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_NAMESPACE",
    ] {
        command.env_remove(name);
    }
    command
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .args(["--no-pager", "--no-replace-objects"])
        .args(args);
    crate::diagnostics::command_output_limited(&mut command, stream, Some(GIT_WAIT), keep)
}

fn full_commit(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn compare(
    stream: &local::Stream,
    cwd: &Path,
    base: &str,
    head: &str,
) -> io::Result<SessionBranchChanges> {
    if !cwd.is_absolute() || base.trim().is_empty() || base.len() > 1024 || !full_commit(head) {
        return Err(io::Error::other(t!("没有有效的分支比较基线或提交")));
    }
    let base = commit(stream, cwd, base)?;
    let resolved_head = commit(stream, cwd, head)?;
    if !resolved_head.eq_ignore_ascii_case(head) {
        return Err(io::Error::other(t!("没有有效的分支比较基线或提交")));
    }
    // Both arguments are now full commits. diff-tree cannot read dirty files or run
    // a clean filter. Turn off external diff/textconv, recursive submodule diffs and renames.
    let mut patch = git(
        stream,
        cwd,
        &[
            "diff-tree",
            "--no-commit-id",
            "-r",
            "--patch",
            "--unified=3",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-relative",
            "--no-renames",
            "--submodule=short",
            "--ignore-submodules=none",
            &base,
            &resolved_head,
            "--",
        ],
        PATCH_BYTES as u64 + 1,
    )?;
    let truncated = patch.len() > PATCH_BYTES;
    if truncated {
        // End at a newline where possible; never pretend the prefix has a complete final line.
        let end = patch[..PATCH_BYTES]
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(PATCH_BYTES, |i| i + 1);
        patch.truncate(end);
    }
    Ok(SessionBranchChanges {
        base,
        head: resolved_head,
        patch: String::from_utf8_lossy(&patch).into_owned(),
        truncated,
    })
}

fn commit(stream: &local::Stream, cwd: &Path, reference: &str) -> io::Result<String> {
    let oid = git(
        stream,
        cwd,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{reference}^{{commit}}"),
        ],
        256,
    )?;
    let oid = String::from_utf8_lossy(&oid).trim().to_owned();
    if !full_commit(&oid) {
        return Err(io::Error::other(t!("没有有效的分支比较基线或提交")));
    }
    Ok(oid)
}
