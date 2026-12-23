//! Read-only Git worktree changes against HEAD, including untracked files.
//! Git runs with no optional locks, fsmonitor, external diff or textconv. Patches
//! are capped per file and in all. Files beyond the patch cap still list their counts.
use fibo_core::git::command as git;
use fibo_remote::protocol as rp;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const FILE_PATCH: usize = 64 * 1024;
const ALL_PATCHES: usize = 512 * 1024;
/// Untracked files listed at most; a tree with more has a missing ignore rule.
const UNTRACKED: usize = 1000;
/// An untracked file larger than this is listed without its lines counted.
const COUNTED: u64 = 1024 * 1024;
/// The empty tree: the base for a repository with no commit yet.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

fn output(c: &mut Command) -> io::Result<Option<Vec<u8>>> {
    let out = c.output()?;
    Ok(out.status.success().then_some(out.stdout))
}
/// NUL-separated fields.
fn fields(bytes: &[u8]) -> Vec<String> {
    (bytes.split(|b| *b == 0))
        .filter(|f| !f.is_empty())
        .map(|f| String::from_utf8_lossy(f).into_owned())
        .collect()
}

/// The diff of the work tree holding `cwd`, or `None` outside Git.
pub fn read(cwd: &Path) -> io::Result<Option<rp::Diff>> {
    let not_git = || io::Error::other(t!("这里不是 git 仓库"));
    if !cwd.is_dir() {
        return Err(io::Error::other(t!("目录不存在")));
    }
    let Some(top) = output(git(cwd).args(["rev-parse", "--show-toplevel"]))? else {
        return Ok(None);
    };
    // Only the line's end: a folder's name may itself end in a space.
    let top = String::from_utf8_lossy(&top);
    let top = PathBuf::from(top.strip_suffix('\n').unwrap_or(&top));
    let branch = output(git(&top).args(["symbolic-ref", "--short", "-q", "HEAD"]))?
        .map(|b| String::from_utf8_lossy(&b).trim().to_owned())
        .unwrap_or_default();
    let head = output(git(&top).args(["rev-parse", "--verify", "-q", "HEAD"]))?.is_some();
    let base = if head { "HEAD" } else { EMPTY_TREE };
    let diff = |extra: &[&str]| {
        let mut c = git(&top);
        // Even with optional locks off, diff can rewrite the index stat cache
        // when an atomic replacement restored the same bytes as HEAD.
        c.args(["-c", "diff.autoRefreshIndex=false"])
            .args(["diff", "-M", "--no-color", "--no-ext-diff", "--no-textconv"])
            .args(extra)
            .args([base, "--"]);
        c
    };
    let mut files = tracked(
        &output(&mut diff(&["--name-status", "-z"]))?.ok_or_else(not_git)?,
        &output(&mut diff(&["--numstat", "-z"]))?.ok_or_else(not_git)?,
    );
    let mut budget = ALL_PATCHES;
    let mut truncated = patches(&mut diff(&[]), &mut files, &mut budget)?;
    let untracked = output(git(&top).args(["ls-files", "--others", "--exclude-standard", "-z"]))?
        .ok_or_else(not_git)?;
    let untracked = fields(&untracked);
    truncated |= untracked.len() > UNTRACKED;
    for path in untracked.into_iter().take(UNTRACKED) {
        let file = new_file(&top, path, &mut budget);
        truncated |= file.truncated;
        files.push(file);
    }
    Ok(Some(rp::Diff {
        cwd: top.to_string_lossy().into_owned(),
        branch,
        added: files.iter().map(|f| f.added).sum(),
        removed: files.iter().map(|f| f.removed).sum(),
        files,
        truncated,
        checks: Vec::new(),
        summary: false,
        turn_began: None,
    }))
}

/// With index refresh off, --name-status can include a stat-only change after
/// restoring a file. --numstat and the patch omit those files. Match names,
/// otherwise the next file's patch would be shown under the restored path.
fn tracked(status: &[u8], numstat: &[u8]) -> Vec<rp::DiffFile> {
    let mut statuses = std::collections::HashMap::new();
    let mut s = fields(status).into_iter();
    while let Some(code) = s.next() {
        let renamed = code.starts_with('R') || code.starts_with('C');
        let path = if renamed { s.nth(1) } else { s.next() };
        let Some(path) = path else { break };
        let status = match code.chars().next() {
            Some('A') => "A",
            Some('D') => "D",
            Some('R') => "R",
            _ => "M",
        };
        statuses.insert(path, status);
    }
    // `added\tremoved\tpath`, or for a rename `added\tremoved\t` then old and new apart.
    let mut files = Vec::new();
    let mut n = fields(numstat).into_iter();
    while let Some(line) = n.next() {
        let mut parts = line.splitn(3, '\t');
        let added = parts.next().and_then(|a| a.parse().ok()).unwrap_or(0);
        let removed = parts.next().and_then(|r| r.parse().ok()).unwrap_or(0);
        let path = match parts.next() {
            Some("") => match n.nth(1) {
                Some(path) => path,
                None => break,
            },
            Some(path) => path.to_owned(),
            None => break,
        };
        files.push(rp::DiffFile {
            status: statuses.remove(&path).unwrap_or("M").into(),
            path,
            added,
            removed,
            patch: String::new(),
            truncated: false,
            note: None,
        });
    }
    files
}

/// Each file's section of the full patch, in order, within the caps; a binary file's is
/// empty. Stops git once the whole budget is spent. Whether anything was cut.
fn patches(c: &mut Command, files: &mut [rp::DiffFile], budget: &mut usize) -> io::Result<bool> {
    let mut child = c.stdout(Stdio::piped()).spawn()?;
    let mut lines = BufReader::new(child.stdout.take().expect("piped")).split(b'\n');
    let (mut i, mut cut, mut spent) = (None::<usize>, false, false);
    let mut unread = None;
    while let Some(line) = lines.next().transpose()? {
        if line.starts_with(b"diff --git ") {
            let next = i.map_or(0, |i| i + 1);
            i = Some(next);
            if spent {
                unread = Some(next);
                break;
            }
            continue;
        }
        let Some(file) = i.and_then(|i| files.get_mut(i)) else {
            continue;
        };
        // The header (index, mode, ---/+++), and whatever follows a cut.
        if file.truncated || (file.patch.is_empty() && !line.starts_with(b"@@")) {
            continue;
        }
        let line = String::from_utf8_lossy(&line);
        let need = line.len() + 1;
        if need > *budget || file.patch.len() + need > FILE_PATCH {
            spent |= need > *budget;
            file.truncated = true;
            cut = true;
            continue;
        }
        *budget -= need;
        file.patch.push_str(&line);
        file.patch.push('\n');
    }
    let unread = unread.unwrap_or(files.len());
    for f in files.iter_mut().skip(unread) {
        f.truncated = true;
        cut = true;
    }
    let _ = child.kill();
    let _ = child.wait();
    Ok(cut)
}

/// An untracked file as all added: its lines, and its text as a patch while it fits.
fn new_file(top: &Path, path: String, budget: &mut usize) -> rp::DiffFile {
    let mut file = rp::DiffFile {
        path,
        added: 0,
        removed: 0,
        status: "?".into(),
        patch: String::new(),
        truncated: false,
        note: None,
    };
    let full = top.join(&file.path);
    // Not followed: a link must not show a file outside the tree (a key, say).
    let Ok(meta) = std::fs::symlink_metadata(&full) else {
        return file;
    };
    if !meta.is_file() || meta.len() > COUNTED {
        file.truncated = meta.is_file();
        return file;
    }
    let mut bytes = Vec::new();
    if std::fs::File::open(&full)
        .and_then(|f| f.take(COUNTED).read_to_end(&mut bytes))
        .is_err()
        || bytes.contains(&0)
    {
        return file; // unreadable or binary: listed, nothing to show
    }
    let text = String::from_utf8_lossy(&bytes);
    file.added = text.lines().count() as u32;
    if file.added == 0 {
        return file;
    }
    let mut patch = format!("@@ -0,0 +1,{} @@\n", file.added);
    for line in text.lines() {
        if patch.len() + line.len() + 2 > FILE_PATCH.min(*budget) {
            file.truncated = true;
            break;
        }
        patch.push('+');
        patch.push_str(line);
        patch.push('\n');
    }
    if patch.len() <= *budget {
        *budget -= patch.len();
        file.patch = patch;
    } else {
        file.truncated = true;
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stat_only_path_cannot_steal_the_next_files_counts_or_patch() {
        let status = b"M\0restored\0M\0real\tchange\0R100\0old\0new\0D\0binary\0";
        let counts = b"2\t1\treal\tchange\x000\t0\t\0old\0new\0-\t-\tbinary\0";
        let file = |path: &str, status: &str, added, removed| rp::DiffFile {
            path: path.into(),
            status: status.into(),
            added,
            removed,
            patch: String::new(),
            truncated: false,
            note: None,
        };
        assert_eq!(
            tracked(status, counts),
            [
                file("real\tchange", "M", 2, 1),
                file("new", "R", 0, 0),
                file("binary", "D", 0, 0),
            ]
        );
    }
}

#[cfg(test)]
mod name_tests {
    use super::*;

    #[test]
    fn invalid_utf8_names_are_display_only_and_do_not_collide_with_another_path() {
        let files = tracked(b"M\0bad-\xff\0D\0good\0", b"4\t2\tbad-\xff\x000\t1\tgood\0");
        let expected = serde_json::json!([
            {"path":"bad-\u{fffd}", "added":4, "removed":2, "status":"M","patch":"","truncated":false},
            {"path":"good", "added":0, "removed":1, "status":"D","patch":"","truncated":false}
        ]);
        let writable: Vec<_> = files
            .iter()
            .map(|f| fibo_platform::fs::worktree::valid_path(&f.path))
            .collect();
        assert_eq!(
            (serde_json::to_value(files).unwrap(), writable),
            (expected, vec![false, true])
        );
    }
}
