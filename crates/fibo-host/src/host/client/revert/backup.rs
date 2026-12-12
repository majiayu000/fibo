//! Bounded private recovery images. Never delete a previous backup to make room
//! for another, and never put recovery bytes in a repository's visible files.
use super::{fs, io, Change, Path, Plan, Uuid};
use std::fs as disk;

const STORE_LIMIT: u64 = 256 << 20;
const MAX_BACKUPS: usize = 256;

fn full() -> io::Error {
    io::Error::other(t!("还原备份已满，请先检查运行目录下的 reverted 文件夹"))
}

fn exposed() -> io::Error {
    io::Error::other(t!("备份目录可能被 Git 收录，请先检查运行目录"))
}

fn private_location(runtime: &Path, project: &Path) -> io::Result<()> {
    let runtime = fs::canonical(runtime)?;
    if runtime.starts_with(project) {
        return Err(exposed());
    }
    for parent in runtime.ancestors() {
        match disk::symlink_metadata(parent.join(".git")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
            Ok(_) => (),
        }
        // A developer may keep a throwaway runtime inside an ignored build
        // folder. Both conditions matter: tracked files can be ignored too.
        let run = |args: &[&str]| {
            fibo_core::git::command(&runtime)
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_INDEX_FILE")
                .env_remove("GIT_COMMON_DIR")
                .args(args)
                .output()
        };
        let ignored = run(&["check-ignore", "--quiet", "--", "reverted/"])?;
        let tracked = run(&["ls-files", "--cached", "-z", "--", "reverted/"])?;
        if !ignored.status.success() || !tracked.status.success() || !tracked.stdout.is_empty() {
            return Err(exposed());
        }
        break;
    }
    Ok(())
}

fn space(root: &Path, mut needed: u64, limit: u64) -> io::Result<()> {
    for (n, entry) in disk::read_dir(root)?.enumerate() {
        let entry = entry?;
        if n + 1 >= MAX_BACKUPS {
            return Err(full());
        }
        // Unknown names and links are never followed, removed or silently
        // treated as free space.
        if !entry.file_type()?.is_dir()
            || Uuid::parse_str(&entry.file_name().to_string_lossy()).is_err()
        {
            return Err(exposed());
        }
        for image in disk::read_dir(entry.path())? {
            let metadata = disk::symlink_metadata(image?.path())?;
            if !metadata.is_file() {
                return Err(exposed());
            }
            needed = needed.saturating_add(metadata.len());
        }
    }
    if needed > limit {
        return Err(full());
    }
    Ok(())
}

impl Plan {
    pub(super) fn backup(
        &self,
        after_write: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        private_location(&self.binding.runtime, &self.repo.root)?;
        let root = self.binding.runtime.join("reverted");
        fs::secure_dir(&root)?;
        let files: Vec<_> = self
            .changes
            .iter()
            .map(|change: &Change| {
                let mode = change
                    .expected
                    .image
                    .as_ref()
                    .map(|image| image.contents.mode);
                serde_json::json!({"path":change.path,"mode":mode})
            })
            .collect();
        let manifest =
            serde_json::to_vec(&serde_json::json!({"root":self.repo.root,"files":files}))?;
        let body: u64 = self
            .changes
            .iter()
            .filter_map(|change| change.expected.image.as_ref())
            .map(|image| image.contents.bytes.len() as u64)
            .sum();
        space(&root, body + manifest.len() as u64, STORE_LIMIT)?;
        let dir = root.join(Uuid::new_v4().to_string());
        fs::secure_dir(&dir)?;
        for (number, change) in self.changes.iter().enumerate() {
            if let Some(image) = &change.expected.image {
                fs::write_private(&dir.join(number.to_string()), &image.contents.bytes)?;
            }
        }
        fs::write_private(&dir.join("manifest.json"), &manifest)?;
        after_write(&dir)?;
        // Once every file is on disk, reopen all images and the manifest
        // independently. No worktree write is allowed before this succeeds.
        verify(&dir, "manifest.json", &manifest)?;
        for (number, change) in self.changes.iter().enumerate() {
            if let Some(image) = &change.expected.image {
                verify(&dir, &number.to_string(), &image.contents.bytes)?;
            }
        }
        Ok(())
    }
}

pub(super) fn verify(dir: &Path, name: &str, expected: &[u8]) -> io::Result<()> {
    if fs::worktree::inspect(dir, name, expected.len())?
        .image
        .is_none_or(|s| s.contents.bytes != expected || s.contents.mode != 0o600)
    {
        return Err(io::Error::other(t!("无法核对还原备份，文件未改动")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_or_visible_storage_keeps_previous_recovery_bytes() {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::secure_dir(&root).unwrap();
        let existing = root.join(Uuid::new_v4().to_string());
        fs::secure_dir(&existing).unwrap();
        fs::write_private(&existing.join("0"), b"kept").unwrap();
        assert_eq!(space(&root, 4, 8).map_err(|e| e.to_string()), Ok(()));
        assert_eq!(
            space(&root, 5, 8).unwrap_err().to_string(),
            t!("还原备份已满，请先检查运行目录下的 reverted 文件夹")
        );
        let real = fs::canonical(&root).unwrap();
        assert_eq!(
            private_location(&existing, &real).unwrap_err().to_string(),
            t!("备份目录可能被 Git 收录，请先检查运行目录")
        );
        assert_eq!(disk::read(existing.join("0")).unwrap(), b"kept");
        disk::remove_dir_all(root).unwrap();
    }
}
