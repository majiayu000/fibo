//! Like the phone's review marks, these are local to the reviewing device.
//! Persist only digests, bounded in number, never patches, paths or host names.
use fibo_core::protocol::revert::review_id;
use fibo_remote::protocol::DiffFile;
use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};

const LIMIT: usize = 500;
type Mark = (String, String);
type Marks = VecDeque<Mark>;

#[derive(Default)]
pub(super) struct Reviews {
    entries: Vec<Option<Mark>>,
    marks: Marks,
    path: PathBuf,
}

impl Reviews {
    pub fn load(scope: &str, files: &[DiffFile]) -> io::Result<Self> {
        let path = crate::ui::status_colors::config_dir()
            .ok_or_else(|| io::Error::other(t!("找不到配置目录")))?
            .join("git-reviewed.json");
        Self::from(&path, scope, files)
    }

    fn from(path: &Path, scope: &str, files: &[DiffFile]) -> io::Result<Self> {
        let entries = files
            .iter()
            .map(|file| {
                (!file.truncated && !file.patch.is_empty())
                    .then(|| (review_id(&(scope, &file.path)), review_id(file)))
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
        let checked = !self.marks.contains(&mark);
        Some(move || save(&path, mark, checked))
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

fn save(path: &Path, mark: Mark, checked: bool) -> io::Result<Marks> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fibo_platform::fs::create_private_dir(parent)?;
    let lock = fibo_platform::fs::lock_file(&path.with_extension("lock"))?;
    lock.lock()?;
    let mut marks = read(path)?;
    marks.retain(|(key, _)| key != &mark.0);
    if checked {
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
        }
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
        let read = |scope| Reviews::from(&path, scope, &files).unwrap();
        let state = |seen: Reviews| [seen.at(0), seen.at(1), seen.at(2), seen.at(3)];
        let host = "machine-1/work";
        let initial = [Some(false), Some(false), None, None];
        assert_eq!(state(read(host)), initial);
        let marks = read(host).change(0).unwrap()().unwrap();
        assert_eq!(
            marks,
            VecDeque::from([(review_id(&(host, "source")), review_id(&first))])
        );
        assert_eq!(state(read(host)), [Some(true), Some(false), None, None]);
        assert_eq!(state(read("machine-2/work")), initial);
        assert_eq!(state(read("machine-1/other")), initial);
        read(host).change(1).unwrap()().unwrap();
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
