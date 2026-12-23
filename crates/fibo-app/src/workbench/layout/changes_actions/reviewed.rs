//! Like the phone's review marks, these are local to the reviewing device.
//! Persist only digests, bounded in number, never patches, paths or host names.
use fibo_core::protocol::revert::review_id;
use fibo_remote::protocol::{Diff, DiffFile};
use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};

const LIMIT: usize = 500;
type Mark = (String, String);
type Marks = VecDeque<Mark>;

/// Markers and undo receipts must both stay with the displayed branch.
pub(super) struct Scope(String);

impl Scope {
    pub fn new(machine: &str, diff: &Diff) -> Self {
        // The old three-field scope had no branch evidence. Leave those
        // marks on disk but never attribute them to the current branch.
        Self(review_id(&("git", machine, &diff.cwd, &diff.branch)))
    }

    pub fn id(&self) -> &str {
        &self.0
    }
}

#[derive(Default)]
pub(super) struct Reviews {
    entries: Vec<Option<Mark>>,
    marks: Marks,
    path: PathBuf,
}

impl Reviews {
    pub fn load(scope: &Scope, files: &[DiffFile]) -> io::Result<Self> {
        let path = crate::ui::status_colors::config_dir()
            .ok_or_else(|| io::Error::other(t!("找不到配置目录")))?
            .join("git-reviewed.json");
        Self::from(&path, scope, files)
    }

    fn from(path: &Path, scope: &Scope, files: &[DiffFile]) -> io::Result<Self> {
        let entries = files
            .iter()
            .map(|file| {
                (!file.truncated && !file.patch.is_empty())
                    .then(|| (review_id(&(scope.id(), &file.path)), review_id(file)))
            })
            .collect();
        Ok(Self {
            entries,
            marks: read(path)?,
            path: path.to_owned(),
        })
    }

    pub fn at(&self, index: usize) -> Option<bool> {
        let entry = self.entries.get(index)?.as_ref()?;
        Some(self.marks.contains(entry))
    }

    pub fn change(
        &self,
        index: usize,
    ) -> Option<impl FnOnce() -> io::Result<Marks> + Send + 'static> {
        let mark = self.entries.get(index)?.clone()?;
        let path = self.path.clone();
        let prior = self.marks.iter().find(|(key, _)| *key == mark.0).cloned();
        Some(move || save(&path, mark, prior))
    }

    pub fn saved(&mut self, marks: Marks) {
        self.marks = marks;
    }
}

fn read(path: &Path) -> io::Result<Marks> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Marks::new()),
        Err(error) => Err(error),
    }
}

fn save(path: &Path, mark: Mark, prior: Option<Mark>) -> io::Result<Marks> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fibo_platform::fs::create_private_dir(parent)?;
    let lock = fibo_platform::fs::lock_file(&path.with_extension("lock"))?;
    lock.lock()?;
    let mut marks = read(path)?;
    // The path may have acquired a new review in another panel while
    // this panel still shows the original patch. Never clear that mark.
    if marks.iter().find(|(key, _)| *key == mark.0) != prior.as_ref() {
        return Ok(marks);
    }
    marks.retain(|(key, _)| key != &mark.0);
    if prior.as_ref() != Some(&mark) {
        marks.push_back(mark);
        while marks.len() > LIMIT {
            marks.pop_front();
        }
    }
    fibo_platform::fs::write_private(path, &serde_json::to_vec(&marks)?)?;
    Ok(marks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn file(contents: &str) -> DiffFile {
        DiffFile {
            path: "source".into(),
            status: "M".into(),
            patch: contents.into(),
            added: 1,
            removed: 1,
            truncated: false,
            note: None,
        }
    }

    #[test]
    fn branch_switches_reload_only_that_branch_and_ignore_legacy_marks() {
        let dir = std::env::temp_dir().join(format!(
            "fibo-branch-review-{}",
            fibo_core::protocol::RequestId::fresh().client
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("marks.json");
        let read = |branch: &str, patch: &str| {
            let diff = Diff {
                cwd: "/fixture/work".into(),
                branch: branch.into(),
                files: vec![file(patch)],
                added: 1,
                removed: 1,
                truncated: false,
                checks: vec![],
                summary: false,
                turn_began: None,
            };
            Reviews::from(&path, &Scope::new("host-1", &diff), &diff.files).unwrap()
        };
        let patch = "-old\n+agent\n";
        let later = "-old\n+later\n";
        let reload = || {
            [
                read("main", patch).at(0),
                read("feature/one", patch).at(0),
                read("main", later).at(0),
                read("", patch).at(0),
            ]
        };
        // Independent SHA-256 of the compact JSON tuples and DiffFile values.
        let main = "8ec6b156cef324be424c1db3c1cd0e4cab5e66a0221642d8660424b239f4e5a3";
        let feature = "76f61f3679eda0e07adf3ba3c873a07aff825ede1a40b9ae329cb3f5a3bba865";
        let legacy = "944caf136cd462f5263adc75f202b93d83be8df664667b96fae484b6f529acec";
        let old = "2a761f7b1f1552f597f1e64ee4856c072ed936530434940eb4acfa459fcd6c3a";
        let new = "14d9f4fa30b6defe8a42abd68f3c48b3b0669b73e42505bf05c232199e70dcb8";
        read("main", patch).change(0).unwrap()().unwrap();
        assert_eq!(
            reload(),
            [Some(true), Some(false), Some(false), Some(false)]
        );
        let stale_clear = read("main", patch).change(0).unwrap();
        read("feature/one", patch).change(0).unwrap()().unwrap();
        assert_eq!(reload(), [Some(true), Some(true), Some(false), Some(false)]);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!(r#"[["{main}","{old}"],["{feature}","{old}"]]"#)
        );
        read("main", later).change(0).unwrap()().unwrap();
        assert_eq!(
            stale_clear().unwrap(),
            VecDeque::from([
                (feature.to_owned(), old.to_owned()),
                (main.to_owned(), new.to_owned())
            ])
        );
        assert_eq!(reload(), [Some(false), Some(true), Some(true), Some(false)]);
        read("feature/one", patch).change(0).unwrap()().unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!(r#"[["{main}","{new}"]]"#)
        );
        assert_eq!(
            reload(),
            [Some(false), Some(false), Some(true), Some(false)]
        );

        let old_file = format!(r#"[["{legacy}","{old}"]]"#);
        fs::write(&path, &old_file).unwrap();
        assert_eq!(reload(), [Some(false); 4]);
        assert_eq!(fs::read_to_string(&path).unwrap(), old_file);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reviewed_files_are_local_to_a_host_worktree_and_exact_patch() {
        let dir = std::env::temp_dir().join(format!(
            "fibo-review-{}",
            fibo_core::protocol::RequestId::fresh().client
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("marks.json");
        let first = file("-old\n+agent\n");
        let mut truncated = first.clone();
        truncated.truncated = true;
        let files = [first.clone(), file("-old\n+later\n"), truncated, file("")];
        let read = |scope: &str| Reviews::from(&path, &Scope(scope.to_owned()), &files).unwrap();
        let state = |seen: Reviews| [seen.at(0), seen.at(1), seen.at(2), seen.at(3)];
        let host = "machine-1/work";
        let initial = [Some(false), Some(false), None, None];
        assert_eq!(state(read(host)), initial);
        // Independently computed SHA-256 digests of the compact JSON
        // ["machine-1/work","source"] and the two complete DiffFile objects.
        let key = "216425da04ef846ccf0c5fc42a3e90841eb7cb2ef9d395eedf5d4385c08f2fd3";
        let old = "2a761f7b1f1552f597f1e64ee4856c072ed936530434940eb4acfa459fcd6c3a";
        let new = "14d9f4fa30b6defe8a42abd68f3c48b3b0669b73e42505bf05c232199e70dcb8";
        let marks = read(host).change(0).unwrap()().unwrap();
        assert_eq!(marks, VecDeque::from([(key.to_owned(), old.to_owned())]));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!(r#"[["{key}","{old}"]]"#)
        );
        assert_eq!(state(read(host)), [Some(true), Some(false), None, None]);
        assert_eq!(state(read("machine-2/work")), initial);
        assert_eq!(state(read("machine-1/other")), initial);
        let clear_old = read(host).change(0).unwrap();
        read(host).change(1).unwrap()().unwrap();
        let replacement = format!(r#"[["{key}","{new}"]]"#);
        assert_eq!(fs::read_to_string(&path).unwrap(), replacement);
        assert_eq!(
            clear_old().unwrap(),
            VecDeque::from([(key.to_owned(), new.to_owned())])
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), replacement);
        assert_eq!(state(read(host)), [Some(false), Some(true), None, None]);
        read(host).change(1).unwrap()().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"[]");
        let pending = read(host).change(0).unwrap();
        fs::write(&path, b"bad json").unwrap();
        assert_eq!(pending().unwrap_err().kind(), io::ErrorKind::Other);
        assert_eq!(fs::read(&path).unwrap(), b"bad json");
        fs::remove_dir_all(dir).unwrap();
    }
}
