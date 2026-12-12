//! A staged file stays private until it is the verified destination. No
//! permission from the previous owner is applied before this check.
use super::*;
use crate::fs::worktree::{Installed, metadata};
use std::fs::Permissions;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;

fn stage(file: &mut File, previous: Option<&Image>, next: &Contents) -> io::Result<Image> {
    let meta = file.metadata()?;
    let actual = metadata::read(file, &meta)?;
    let original = previous.and_then(|image| image.contents.attributes.as_ref());
    // For a missing file being restored from a backup, next carries its
    // original identity even though previous is None.
    if meta.mode() & 0o077 != 0
        || meta.len() != 0
        || original.is_some_and(|attrs| attrs != &actual)
        || next
            .attributes
            .as_ref()
            .is_some_and(|attrs| attrs != &actual)
    {
        return Err(io::ErrorKind::Unsupported.into());
    }
    file.write_all(&next.bytes)?;
    file.sync_all()?;
    Ok(Image {
        contents: Contents {
            bytes: next.bytes.clone(),
            mode: meta.mode() & 0o777,
            attributes: Some(actual),
        },
        id: open_file_id(file)?,
        modified: file.metadata()?.modified()?,
    })
}

fn publish_mode(
    dir: &File,
    name: &CStr,
    file: &File,
    mut state: State,
    mode: u32,
) -> io::Result<Installed> {
    // Recheck the directory entry against the open descriptor immediately
    // before widening permissions. On failure preserve the private receipt.
    if !verified(dir, name, &state) {
        return Err(changed());
    }
    let mut permission_error = None;
    let image = state.image.as_mut().ok_or_else(invalid)?;
    if image.contents.mode != mode {
        match file.set_permissions(Permissions::from_mode(mode)) {
            Ok(()) => {
                image.contents.mode = mode;
                if let Err(error) = file.sync_all() {
                    permission_error = Some(error.to_string());
                }
            }
            Err(error) => permission_error = Some(error.to_string()),
        }
    }
    if !verified(dir, name, &state) {
        return Err(changed());
    }
    Ok(Installed {
        state,
        retained: None,
        permission_error,
    })
}

/// The caller can veto cleanup after publication without losing the receipt.
pub fn install(
    root: &Path,
    relative: &str,
    expected: &State,
    next: Option<&Contents>,
    trash: Option<&Path>,
    before_discard: impl FnOnce() -> io::Result<()>,
) -> io::Result<Installed> {
    install_checked(
        root,
        relative,
        expected,
        next,
        trash,
        (|| {}, || {}),
        before_discard,
    )
}

#[cfg(test)]
pub(in crate::fs::worktree) fn replace(
    root: &Path,
    relative: &str,
    expected: &State,
    next: Option<&Contents>,
    trash: Option<&Path>,
) -> io::Result<State> {
    install(root, relative, expected, next, trash, || Ok(())).map(|done| done.state)
}

#[cfg(test)]
pub(super) fn replace_checked(
    root: &Path,
    relative: &str,
    expected: &State,
    next: Option<&Contents>,
    trash: Option<&Path>,
    before_rename: impl FnOnce(),
    before_rollback: impl FnOnce(),
) -> io::Result<State> {
    install_checked(
        root,
        relative,
        expected,
        next,
        trash,
        (before_rename, before_rollback),
        || Ok(()),
    )
    .map(|done| done.state)
}

fn install_checked(
    root: &Path,
    relative: &str,
    expected: &State,
    next: Option<&Contents>,
    trash: Option<&Path>,
    (before_rename, before_rollback): (impl FnOnce(), impl FnOnce()),
    before_discard: impl FnOnce() -> io::Result<()>,
) -> io::Result<Installed> {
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
        return Ok(Installed {
            state: State {
                parent: expected.parent,
                image: None,
            },
            retained: None,
            permission_error: None,
        });
    };
    if next.mode & !0o777 != 0 {
        return Err(invalid());
    }
    let mut file = open(&dir, &temp, libc::O_RDWR | libc::O_CREAT | libc::O_EXCL)?;
    let empty = state(&dir, &temp, 0)?;
    if empty.image.as_ref().map(|image| image.id) != Some(open_file_id(&file)?) {
        return Err(retained(&temp));
    }
    let image = match stage(&mut file, old, next) {
        Ok(image) => image,
        Err(error) if verified(&dir, &temp, &empty) => {
            discard_verified(&dir, &temp, &empty)?;
            return Err(error);
        }
        Err(error) => {
            // A partial write cannot be verified. It was never made public.
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "{error} (private temporary file: {})",
                    temp.to_string_lossy()
                ),
            ));
        }
    };
    let staged = State {
        parent: expected.parent,
        image: Some(image),
    };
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
        return publish_mode(&dir, &name, &file, staged, next.mode);
    }
    if verified(&dir, &temp, expected) {
        let mut installed =
            publish_mode(&dir, &name, &file, staged, next.mode).map_err(|_| retained(&temp))?;
        if before_discard()
            .and_then(|()| discard_verified(&dir, &temp, expected))
            .is_err()
        {
            installed.retained =
                Some(Path::new(relative).with_file_name(temp.to_string_lossy().as_ref()));
        }
        return Ok(installed);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn mismatched_group_is_refused_before_writing_or_chmod_even_for_an_absent_file() {
        let root = std::env::temp_dir().canonicalize().unwrap().join(unique());
        fs::create_dir(&root).unwrap();
        let path = root.join("temporary");
        let mut file = crate::fs::private_file()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let meta = file.metadata().unwrap();
        let mut wrong = metadata::read(&file, &meta).unwrap();
        wrong.group = wrong.group.wrapping_add(1);
        let previous = Image {
            contents: Contents {
                bytes: b"before".to_vec(),
                mode: 0o640,
                attributes: Some(wrong.clone()),
            },
            id: open_file_id(&file).unwrap(),
            modified: meta.modified().unwrap(),
        };
        for existing in [true, false] {
            let next = Contents {
                bytes: b"must stay private".to_vec(),
                mode: 0o640,
                attributes: (!existing).then(|| wrong.clone()),
            };
            let error = stage(&mut file, existing.then_some(&previous), &next).unwrap_err();
            let after = file.metadata().unwrap();
            assert_eq!(
                (
                    error.kind(),
                    fs::read(&path).unwrap(),
                    after.mode() & 0o777,
                    after.modified().unwrap()
                ),
                (
                    io::ErrorKind::Unsupported,
                    Vec::<u8>::new(),
                    0o600,
                    meta.modified().unwrap()
                )
            );
        }
        drop(file);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_temporary_stays_private_until_the_target_has_been_installed_and_verified() {
        let root = std::env::temp_dir().canonicalize().unwrap().join(unique());
        fs::create_dir(&root).unwrap();
        let path = root.join("target");
        let next = Contents {
            bytes: b"reviewed".to_vec(),
            mode: 0o640,
            attributes: None,
        };
        for existing in [false, true] {
            if existing {
                fs::write(&path, b"original").unwrap();
            }
            let seen = inspect(&root, "target", 64).unwrap();
            let during = || {
                let entries: Vec<_> = fs::read_dir(&root)
                    .unwrap()
                    .map(Result::unwrap)
                    .filter(|entry| entry.path() != path)
                    .map(|entry| {
                        (
                            fs::read(entry.path()).unwrap(),
                            entry.metadata().unwrap().mode() & 0o777,
                        )
                    })
                    .collect();
                assert_eq!(entries, [(b"reviewed".to_vec(), 0o600)]);
            };
            let result = install_checked(
                &root,
                "target",
                &seen,
                Some(&next),
                None,
                (during, || {}),
                || Ok(()),
            )
            .unwrap();
            let after = fs::metadata(&path).unwrap();
            let data = result.state.image.unwrap();
            assert_eq!(
                (
                    fs::read(&path).unwrap(),
                    after.mode() & 0o777,
                    data.contents.bytes,
                    data.contents.mode,
                    result.retained,
                    result.permission_error
                ),
                (
                    b"reviewed".to_vec(),
                    0o640,
                    b"reviewed".to_vec(),
                    0o640,
                    None,
                    None
                )
            );
        }
        fs::remove_dir_all(root).unwrap();
    }
}
