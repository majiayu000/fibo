//! Resolve the live worktree, then use only literal index and object reads.
//! Do not check out through Git: that may run filters or replace a concurrent edit.
use super::{Status, LIMIT};
use fibo_core::git;
use fibo_platform::fs::{canonical, file_id, FileId};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Repository {
    pub root: PathBuf,
    id: FileId,
    head: String,
    branch: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Blob {
    pub id: String,
    pub executable: bool,
}

fn command(dir: &Path) -> Command {
    let mut command = git::command(dir);
    command
        .arg("--literal-pathspecs")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1");
    command
}

fn checked(result: io::Result<Output>) -> io::Result<Vec<u8>> {
    let output = result?;
    if !output.status.success() {
        return Err(io::Error::other(t!(
            "无法核对 Git 工作树，请重新打开改动面板"
        )));
    }
    Ok(output.stdout)
}

fn line(bytes: &[u8]) -> io::Result<&str> {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| text.strip_suffix('\n'))
        .filter(|value| !value.is_empty() && !value.contains('\n'))
        .ok_or_else(|| io::Error::other(t!("无法核对 Git 工作树，请重新打开改动面板")))
}

impl Repository {
    pub fn open(cwd: &Path) -> io::Result<Self> {
        if !cwd.is_absolute() {
            return Err(io::Error::other(t!("当前目录不是 Git 工作树")));
        }
        let top = command(cwd)
            .args(["rev-parse", "--show-toplevel"])
            .output()?;
        if !top.status.success() {
            return Err(io::Error::other(t!("当前目录不是 Git 工作树")));
        }
        let root = canonical(Path::new(line(&top.stdout)?))?;
        if !canonical(cwd)?.starts_with(&root) {
            return Err(io::Error::other(t!(
                "无法核对 Git 工作树，请重新打开改动面板"
            )));
        }
        let id = file_id(&root, &std::fs::metadata(&root)?)?;
        let branch = command(&root)
            .args(["symbolic-ref", "-q", "HEAD"])
            .output()?;
        if !matches!(branch.status.code(), Some(0 | 1)) {
            return Err(io::Error::other(t!(
                "无法核对 Git 工作树，请重新打开改动面板"
            )));
        }
        let head = command(&root)
            .args(["rev-parse", "--verify", "-q", "HEAD"])
            .output()?;
        let head = if head.status.success() {
            line(&head.stdout)?.to_owned()
        } else if !branch.stdout.is_empty() && head.status.code() == Some(1) {
            String::new()
        } else {
            return Err(io::Error::other(t!(
                "无法核对 Git 工作树，请重新打开改动面板"
            )));
        };
        Ok(Self {
            root,
            id,
            head,
            branch: branch.stdout,
        })
    }

    fn query(&self, args: &[&str]) -> Result<Vec<u8>, Status> {
        checked(command(&self.root).args(args).output()).map_err(|e| Status::Failed(e.to_string()))
    }

    /// A stage-zero regular file identical to HEAD, or an ordinary untracked name.
    /// Staged, mixed, unmerged, renamed, filtered and submodule entries are never rewritten.
    pub fn baseline(&self, path: &str) -> Result<Option<Blob>, Status> {
        let index = self.query(&["ls-files", "--stage", "-z", "--", path])?;
        let tree = if self.head.is_empty() {
            Vec::new()
        } else {
            self.query(&["ls-tree", "-z", &self.head, "--", path])?
        };
        if tree.is_empty() && index.is_empty() {
            return Ok(None);
        }
        if index.is_empty() || tree.is_empty() {
            return Err(Status::Staged);
        }
        let entry = std::str::from_utf8(&tree).map_err(|_| Status::Unsupported)?;
        let (meta, actual) = entry.split_once('\t').ok_or(Status::Unsupported)?;
        let (mode, id) = meta.split_once(" blob ").ok_or(Status::Unsupported)?;
        if !matches!(mode, "100644" | "100755") || actual != format!("{path}\0") {
            return Err(Status::Unsupported);
        }
        if index != format!("{mode} {id} 0\t{path}\0").as_bytes() {
            return Err(Status::Staged);
        }
        // Writing a blob directly is only equivalent to restoring a worktree
        // file when there is no line-ending or encoding conversion. Never
        // invoke user-defined clean/smudge filters to guess the mapping.
        let autocrlf = command(&self.root)
            .args(["config", "--bool", "--get", "core.autocrlf"])
            .output()
            .map_err(|error| Status::Failed(error.to_string()))?;
        if !matches!(
            (autocrlf.status.code(), autocrlf.stdout.as_slice()),
            (Some(1), b"") | (Some(0), b"false\n")
        ) {
            return Err(Status::Unsupported);
        }
        let attrs = self.query(&[
            "check-attr",
            "-z",
            "filter",
            "working-tree-encoding",
            "ident",
            "eol",
            "text",
            "crlf",
            "--",
            path,
        ])?;
        let fields: Vec<_> = attrs.split(|b| *b == 0).collect();
        let (groups, tail) = fields.as_chunks::<3>();
        if groups.len() != 6
            || tail != [b""]
            || groups.iter().any(|field| {
                field[0] != path.as_bytes() || !matches!(field[2], b"unspecified" | b"unset")
            })
        {
            return Err(Status::Unsupported);
        }
        Ok(Some(Blob {
            id: id.to_owned(),
            executable: mode == "100755",
        }))
    }

    pub fn bytes(&self, blob: &Blob) -> Result<Vec<u8>, Status> {
        let size = self.query(&["cat-file", "-s", &blob.id])?;
        let size = line(&size)
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|size| *size <= LIMIT)
            .ok_or(Status::Unsupported)?;
        let bytes = self.query(&["cat-file", "blob", &blob.id])?;
        if bytes.len() != size || bytes.contains(&0) || std::str::from_utf8(&bytes).is_err() {
            return Err(Status::Unsupported);
        }
        Ok(bytes)
    }

    pub fn untracked(&self, path: &str) -> Result<bool, Status> {
        let files = self.query(&[
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            path,
        ])?;
        Ok(files == format!("{path}\0").as_bytes())
    }
}
