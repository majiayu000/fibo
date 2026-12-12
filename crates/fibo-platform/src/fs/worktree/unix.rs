use super::{Contents, Image, Path, State, valid_path};
use crate::fs::open_file_id;
use std::ffi::{CStr, CString};
use std::fs::{File, Permissions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Component;
use std::sync::atomic::{AtomicU64, Ordering};

const DIRECTORY: i32 = libc::O_RDONLY | libc::O_DIRECTORY;
const READ: i32 = libc::O_RDONLY | libc::O_NONBLOCK;

fn invalid() -> io::Error {
    io::ErrorKind::InvalidInput.into()
}
fn changed() -> io::Error {
    io::Error::other("the file changed after it was reviewed")
}

fn open(dir: &File, name: &CStr, flags: i32) -> io::Result<File> {
    // SAFETY: dir and the terminated name stay live. O_CREAT needs a mode.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            0o600 as libc::c_int,
        )
    };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat returned a new descriptor, now owned by file.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn directory(path: &Path) -> io::Result<File> {
    if !path.is_absolute() {
        return Err(invalid());
    }
    let mut dir = File::open("/")?;
    for component in path.components() {
        let Component::Normal(part) = component else {
            if component == Component::RootDir {
                continue;
            }
            return Err(invalid());
        };
        dir = open(&dir, &CString::new(part.as_bytes())?, DIRECTORY)?;
    }
    Ok(dir)
}

/// Never cross a nested worktree. An unreadable .git also counts as a boundary.
fn entry(root: &Path, relative: &str) -> io::Result<(File, CString)> {
    if !valid_path(relative) {
        return Err(invalid());
    }
    let mut dir = directory(root)?;
    let mut parts = relative.split('/');
    let name = parts.next_back().ok_or_else(invalid)?;
    for part in parts {
        dir = open(&dir, &CString::new(part)?, DIRECTORY)?;
        match open(&dir, c".git", READ) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            _ => return Err(invalid()),
        }
    }
    Ok((dir, CString::new(name)?))
}

fn read_image(file: &mut File, limit: usize) -> io::Result<Image> {
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.len() > limit as u64
        || meta.mode() & 0o7000 != 0
        || meta.uid() != unsafe { libc::geteuid() }
    {
        return Err(invalid());
    }
    let attributes = super::metadata::read(file, &meta)?;
    let id = open_file_id(file)?;
    let modified = meta.modified()?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    let after = file.metadata()?;
    if bytes.len() as u64 != meta.len()
        || after.modified()? != modified
        || after.mode() != meta.mode()
        || after.nlink() != 1
        || after.uid() != meta.uid()
        || super::metadata::read(file, &after)? != attributes
    {
        return Err(changed());
    }
    Ok(Image {
        contents: Contents {
            bytes,
            mode: meta.mode() & 0o777,
            attributes: Some(attributes),
        },
        id,
        modified,
    })
}

fn state(dir: &File, name: &CStr, limit: usize) -> io::Result<State> {
    let image = match open(dir, name, READ) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        result => Some(read_image(&mut result?, limit)?),
    };
    Ok(State {
        parent: open_file_id(dir)?,
        image,
    })
}

pub fn inspect(root: &Path, relative: &str, limit: usize) -> io::Result<State> {
    let (dir, name) = entry(root, relative)?;
    state(&dir, &name, limit)
}

/// Atomic exchange for an existing file, exclusive rename for a missing name.
/// Never fall back to a plain, overwriting rename.
fn rename(dir: &File, from: &CStr, target: &File, to: &CStr, exchange: bool) -> io::Result<()> {
    // SAFETY: both directory handles and the C strings live through the call.
    #[cfg(target_os = "macos")]
    let result = unsafe {
        libc::renameatx_np(
            dir.as_raw_fd(),
            from.as_ptr(),
            target.as_raw_fd(),
            to.as_ptr(),
            if exchange {
                libc::RENAME_SWAP
            } else {
                libc::RENAME_EXCL
            },
        )
    };
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            dir.as_raw_fd(),
            from.as_ptr(),
            target.as_raw_fd(),
            to.as_ptr(),
            if exchange {
                libc::RENAME_EXCHANGE
            } else {
                libc::RENAME_NOREPLACE
            },
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn verified(dir: &File, name: &CStr, expected: &State) -> bool {
    let limit = expected
        .image
        .as_ref()
        .map_or(0, |s| s.contents.bytes.len());
    state(dir, name, limit).as_ref().ok() == Some(expected)
}

fn discard_verified(dir: &File, name: &CStr, expected: &State) -> io::Result<()> {
    // A swap can put a concurrent writer's *real* file at this temporary
    // name. Never infer ownership from the name, even after a rollback.
    if expected.image.is_none() || !verified(dir, name, expected) {
        return Err(retained(name));
    }
    // SAFETY: both the directory descriptor and terminated component are live.
    if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) } != 0 {
        return Err(retained(name));
    }
    Ok(())
}

fn unique() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!(
        "fibo-{}-{}-{}",
        std::process::id(),
        time.as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Write under a fresh name first. On an exchange, verify the displaced file
/// *again* before discarding our backed-up copy. If a different file won the
/// race, put it back without overwriting any newer arrival.
pub fn replace(
    root: &Path,
    relative: &str,
    expected: &State,
    next: Option<&Contents>,
    trash: Option<&Path>,
) -> io::Result<State> {
    replace_checked(root, relative, expected, next, trash, || {}, || {})
}

fn replace_checked(
    root: &Path,
    relative: &str,
    expected: &State,
    next: Option<&Contents>,
    trash: Option<&Path>,
    before_rename: impl FnOnce(),
    before_rollback: impl FnOnce(),
) -> io::Result<State> {
    let (dir, name) = entry(root, relative)?;
    let old = expected.image.as_ref();
    let limit = old.map_or(0, |s| s.contents.bytes.len());
    if &state(&dir, &name, limit)? != expected {
        return Err(changed());
    }
    let temp = CString::new(format!(".{}", unique()))?;
    let Some(next) = next else {
        if old.is_none() {
            return Err(invalid());
        }
        before_rename();
        rename(&dir, &name, &dir, &temp, false)?;
        let moved = (|| {
            if &state(&dir, &temp, limit)? != expected {
                return Err(changed());
            }
            into_trash(&dir, &temp, &root.join(relative), trash)
        })();
        if let Err(e) = moved {
            rename(&dir, &temp, &dir, &name, false).map_err(|_| retained(&temp))?;
            return Err(e);
        }
        return Ok(State {
            parent: expected.parent,
            image: None,
        });
    };
    if next.mode & !0o777 != 0 {
        return Err(invalid());
    }
    let mut file = open(&dir, &temp, libc::O_RDWR | libc::O_CREAT | libc::O_EXCL)?;
    let staged = (|| {
        // Check for an inherited ACL before writing any sensitive bytes.
        let attributes = super::metadata::read(&file, &file.metadata()?)?;
        file.write_all(&next.bytes)?;
        file.set_permissions(Permissions::from_mode(next.mode))?;
        file.sync_all()?;
        Ok::<_, io::Error>(State {
            parent: expected.parent,
            image: Some(Image {
                contents: Contents {
                    attributes: Some(attributes),
                    ..next.clone()
                },
                id: open_file_id(&file)?,
                modified: file.metadata()?.modified()?,
            }),
        })
    })()
    .map_err(|error| {
        // No complete trusted image exists for a partial write. Leave it alone.
        io::Error::new(
            error.kind(),
            format!("{error} (temporary file: {})", temp.to_string_lossy()),
        )
    })?;
    let actual = staged
        .image
        .as_ref()
        .and_then(|s| s.contents.attributes.as_ref());
    let required = next
        .attributes
        .as_ref()
        .or_else(|| old.and_then(|s| s.contents.attributes.as_ref()));
    if required.is_some() && required != actual {
        discard_verified(&dir, &temp, &staged)?;
        return Err(io::ErrorKind::Unsupported.into());
    }
    if !verified(&dir, &temp, &staged) {
        return Err(retained(&temp));
    }
    if !verified(&dir, &name, expected) {
        discard_verified(&dir, &temp, &staged)?;
        return Err(changed());
    }
    before_rename();
    if let Err(error) = rename(&dir, &temp, &dir, &name, old.is_some()) {
        discard_verified(&dir, &temp, &staged)?;
        return Err(error);
    }
    if !verified(&dir, &name, &staged) {
        // A competing arrival must not be overwritten to put the old file back.
        return Err(if old.is_some() {
            retained(&temp)
        } else {
            changed()
        });
    }
    if old.is_none() {
        return Ok(staged);
    }
    if verified(&dir, &temp, expected) {
        discard_verified(&dir, &temp, expected)?;
        return Ok(staged);
    }
    // The user changed the file just before the first exchange. Reverse
    // it only while our own image is still installed. A second arrival
    // during this swap winds up at temp and must survive there.
    if !verified(&dir, &name, &staged) {
        return Err(retained(&temp));
    }
    before_rollback();
    rename(&dir, &temp, &dir, &name, true).map_err(|_| retained(&temp))?;
    discard_verified(&dir, &temp, &staged)?;
    Err(changed())
}

fn retained(temp: &CStr) -> io::Error {
    io::Error::other(format!(
        "a concurrent change was retained beside the file as {}",
        temp.to_string_lossy()
    ))
}

fn into_trash(dir: &File, temp: &CStr, path: &Path, fixture: Option<&Path>) -> io::Result<()> {
    let name = path.file_name().ok_or_else(invalid)?;
    let home = crate::dirs::home().ok_or_else(invalid)?;
    #[cfg(target_os = "macos")]
    let base = home.join(".Trash");
    #[cfg(target_os = "linux")]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"))
        .join("Trash/files");
    let destination = fixture.unwrap_or(&base);
    if fixture.is_none() {
        crate::fs::create_private_dir(destination)?;
    }
    let target = directory(&crate::fs::canonical(destination)?)?;
    let as_name = CString::new(format!("{}-{}", unique(), name.to_string_lossy()))?;
    #[cfg(target_os = "linux")]
    let info = if fixture.is_none() {
        Some(trash_info(&base, &as_name, path)?)
    } else {
        None
    };
    let result = rename(dir, temp, &target, &as_name, false);
    #[cfg(target_os = "linux")]
    if let Some(info) = info
        && result.is_err()
    {
        let _ = std::fs::remove_file(info);
    }
    result
}

#[cfg(target_os = "linux")]
fn trash_info(files: &Path, name: &CStr, original: &Path) -> io::Result<std::path::PathBuf> {
    use std::fmt::Write;
    let folder = files.parent().ok_or_else(invalid)?.join("info");
    crate::fs::create_private_dir(&folder)?;
    let path = folder.join(format!("{}.trashinfo", name.to_string_lossy()));
    let mut encoded = String::new();
    for b in original.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(b) {
            encoded.push(*b as char);
        } else {
            let _ = write!(encoded, "%{b:02X}");
        }
    }
    // SAFETY: localtime_r fills this caller-owned tm.
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm = std::mem::MaybeUninit::uninit();
    if unsafe { libc::localtime_r(&now, tm.as_mut_ptr()) }.is_null() {
        return Err(io::Error::last_os_error());
    }
    let tm = unsafe { tm.assume_init() };
    let info = format!(
        "[Trash Info]\nPath={encoded}\nDeletionDate={:04}-{:02}-{:02}T{:02}:{:02}:{:02}\n",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    );
    let mut file = crate::fs::private_file()
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.write_all(info.as_bytes())?;
    file.sync_all()?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().canonicalize().unwrap().join(unique());
            fs::create_dir(&root).unwrap();
            Self(root)
        }
        fn files(&self, name: &str) -> Vec<(String, Vec<u8>)> {
            let mut entries: Vec<_> = fs::read_dir(self.0.join(name))
                .unwrap()
                .map(|entry| {
                    let e = entry.unwrap();
                    (
                        e.file_name().into_string().unwrap(),
                        fs::read(e.path()).unwrap(),
                    )
                })
                .collect();
            entries.sort();
            entries
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn change_preserves_mode_and_fails_closed_on_stale_identity_or_parent() {
        let d = Fixture::new();
        let dir = d.0.join("src");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("one");
        fs::write(&path, "before").unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o751)).unwrap();
        let before = inspect(&d.0, "src/one", 12).unwrap();
        let after = Contents {
            bytes: b"after!".to_vec(),
            mode: 0o751,
            attributes: before.image.as_ref().unwrap().contents.attributes.clone(),
        };
        fs::write(dir.join("new"), "before").unwrap();
        fs::set_permissions(dir.join("new"), Permissions::from_mode(0o751)).unwrap();
        fs::rename(dir.join("new"), &path).unwrap();
        assert_eq!(
            replace(&d.0, "src/one", &before, Some(&after), None)
                .unwrap_err()
                .to_string(),
            "the file changed after it was reviewed"
        );
        assert_eq!(d.files("src"), [("one".into(), b"before".to_vec())]);
        let live = inspect(&d.0, "src/one", 12).unwrap();
        let installed = replace(&d.0, "src/one", &live, Some(&after), None).unwrap();
        let metadata = fs::metadata(&path).unwrap();
        assert_eq!(
            installed,
            State {
                parent: crate::fs::open_file_id(&File::open(&dir).unwrap()).unwrap(),
                image: Some(Image {
                    contents: after,
                    id: crate::fs::file_id(&path, &metadata).unwrap(),
                    modified: metadata.modified().unwrap()
                }),
            }
        );
        assert_eq!(
            (metadata.mode() & 0o777, d.files("src")),
            (0o751, vec![("one".into(), b"after!".to_vec())])
        );
        let missing = inspect(&d.0, "src/missing", 12).unwrap();
        fs::rename(&dir, d.0.join("parked")).unwrap();
        fs::create_dir(&dir).unwrap();
        assert_eq!(
            replace(
                &d.0,
                "src/missing",
                &missing,
                Some(&live.image.unwrap().contents),
                None
            )
            .unwrap_err()
            .to_string(),
            "the file changed after it was reviewed"
        );
        assert_eq!(
            (d.files("src"), d.files("parked")),
            (vec![], vec![("one".into(), b"after!".to_vec())])
        );
    }

    #[test]
    fn trash_is_recoverable_and_undo_cannot_replace_a_new_arrival() {
        let d = Fixture::new();
        fs::create_dir(d.0.join("src")).unwrap();
        let path = d.0.join("src/a");
        let trash = d.0.join("trash");
        fs::write(&path, "new").unwrap();
        let current = inspect(&d.0, "src/a", 10).unwrap();
        assert_eq!(
            replace(&d.0, "src/a", &current, None, Some(&trash))
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(d.files("src"), [("a".into(), b"new".to_vec())]);
        fs::create_dir(&trash).unwrap();
        let absent = replace(&d.0, "src/a", &current, None, Some(&trash)).unwrap();
        assert_eq!(
            absent,
            State {
                parent: current.parent,
                image: None
            }
        );
        let moved: Vec<_> = d
            .files("trash")
            .into_iter()
            .map(|(name, bytes)| {
                let (tag, file) = name.rsplit_once('-').unwrap();
                let [label, pid, time, index] =
                    tag.split('-').collect::<Vec<_>>().try_into().unwrap();
                let _: u128 = time.parse().unwrap();
                let _: u64 = index.parse().unwrap();
                (
                    label.to_owned(),
                    pid.parse::<u32>().unwrap(),
                    file.to_owned(),
                    bytes,
                )
            })
            .collect();
        assert_eq!(
            moved,
            [(
                "fibo".into(),
                std::process::id(),
                "a".into(),
                b"new".to_vec()
            )]
        );
        let restore = current.image.unwrap().contents;
        fs::write(&path, "someone else").unwrap();
        assert_eq!(
            replace(&d.0, "src/a", &absent, Some(&restore), None)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(d.files("src"), [("a".into(), b"someone else".to_vec())]);
        fs::remove_file(&path).unwrap();
        replace(&d.0, "src/a", &absent, Some(&restore), None).unwrap();
        assert_eq!(d.files("src"), [("a".into(), b"new".to_vec())]);
    }

    #[test]
    fn an_arrival_between_check_and_rename_survives_exchange_trash_and_recreation() {
        let d = Fixture::new();
        fs::create_dir(d.0.join("src")).unwrap();
        let path = d.0.join("src/a");
        let trash = d.0.join("trash");
        fs::create_dir(&trash).unwrap();
        let after = Contents {
            bytes: b"after".to_vec(),
            mode: 0o600,
            attributes: None,
        };
        for (existing, replacement) in [(true, Some(&after)), (true, None), (false, Some(&after))] {
            if existing {
                fs::write(&path, "before").unwrap();
            }
            let seen = inspect(&d.0, "src/a", 12).unwrap();
            let incoming = d.0.join("incoming");
            fs::write(&incoming, "manual").unwrap();
            let before = fs::metadata(&incoming).unwrap();
            let result = replace_checked(
                &d.0,
                "src/a",
                &seen,
                replacement,
                Some(&trash),
                || fs::rename(&incoming, &path).unwrap(),
                || {},
            );
            let kind = if existing {
                io::ErrorKind::Other
            } else {
                io::ErrorKind::AlreadyExists
            };
            assert_eq!(result.unwrap_err().kind(), kind);
            let survivor = fs::metadata(&path).unwrap();
            assert_eq!(
                (
                    d.files("src"),
                    d.files("trash"),
                    survivor.ino(),
                    survivor.modified().unwrap()
                ),
                (
                    vec![("a".into(), b"manual".to_vec())],
                    vec![],
                    before.ino(),
                    before.modified().unwrap()
                )
            );
            fs::remove_file(&path).unwrap();
        }
    }

    #[test]
    fn competing_replacements_before_exchange_and_rollback_both_survive() {
        use std::collections::BTreeMap;
        let d = Fixture::new();
        let src = d.0.join("src");
        fs::create_dir(&src).unwrap();
        let path = src.join("a");
        fs::write(&path, "reviewed").unwrap();
        let seen = inspect(&d.0, "src/a", 32).unwrap();
        let incoming = |name: &str, bytes: &str| {
            let from = d.0.join(name);
            fs::write(&from, bytes).unwrap();
            let meta = fs::metadata(&from).unwrap();
            (from, meta.ino(), meta.modified().unwrap())
        };
        let (first, a, time_a) = incoming("first", "writer A");
        let (second, b, time_b) = incoming("second", "writer B");
        let next = Contents {
            bytes: b"proposed".to_vec(),
            mode: 0o600,
            attributes: None,
        };
        let error = replace_checked(
            &d.0,
            "src/a",
            &seen,
            Some(&next),
            None,
            || fs::rename(&first, &path).unwrap(),
            || fs::rename(&second, &path).unwrap(),
        )
        .unwrap_err();
        let files: BTreeMap<_, _> = fs::read_dir(&src)
            .unwrap()
            .map(|item| {
                let e = item.unwrap();
                let meta = e.metadata().unwrap();
                (
                    meta.ino(),
                    (
                        meta.modified().unwrap(),
                        fs::read_to_string(e.path()).unwrap(),
                    ),
                )
            })
            .collect();
        assert_eq!(
            files,
            BTreeMap::from([
                (a, (time_a, "writer A".to_owned())),
                (b, (time_b, "writer B".to_owned()))
            ])
        );
        assert_eq!(fs::metadata(&path).unwrap().ino(), a);
        let retained = fs::read_dir(&src)
            .unwrap()
            .map(Result::unwrap)
            .find(|entry| entry.metadata().unwrap().ino() == b)
            .unwrap()
            .file_name();
        assert_eq!(
            error.to_string(),
            format!(
                "a concurrent change was retained beside the file as {}",
                retained.to_string_lossy()
            )
        );
    }

    #[test]
    fn neither_links_nested_repositories_nor_ambiguous_paths_are_writable() {
        let d = Fixture::new();
        let outside = Fixture::new();
        fs::write(outside.0.join("file"), "private").unwrap();
        symlink(&outside.0, d.0.join("dir")).unwrap();
        symlink(outside.0.join("file"), d.0.join("sym")).unwrap();
        fs::hard_link(outside.0.join("file"), d.0.join("hard")).unwrap();
        fs::create_dir(d.0.join("repo")).unwrap();
        fs::write(d.0.join("repo/.git"), "gitdir: elsewhere").unwrap();
        for name in [
            "../dir",
            "/abs",
            "./a",
            ".git/config",
            "src/.GIT/index",
            "x//y",
            "x\ny",
            "x\\y",
            "hard",
            "repo/a",
            "",
        ] {
            assert_eq!(
                inspect(&d.0, name, 32).unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{name:?}"
            );
        }
        assert_eq!(
            inspect(&d.0, "sym", 32).unwrap_err().raw_os_error(),
            Some(libc::ELOOP)
        );
        assert_eq!(
            inspect(&d.0, "dir/file", 32).unwrap_err().raw_os_error(),
            Some(libc::ENOTDIR)
        );
        assert_eq!(outside.files(""), [("file".into(), b"private".to_vec())]);
    }
}
