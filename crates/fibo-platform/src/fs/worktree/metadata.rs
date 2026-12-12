//! Do not lose extended file metadata through inode replacement. Most
//! worktree files have none. A system-generated macOS provenance value
//! is allowed only if its exact bytes also occur on the replacement.
use super::Attributes;
use std::fs::{File, Metadata};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;

pub(super) fn read(file: &File, meta: &Metadata) -> io::Result<Attributes> {
    if meta.uid() != unsafe { libc::geteuid() }
        || !meta.is_file()
        || meta.nlink() != 1
        || meta.mode() & 0o7000 != 0
    {
        return Err(unsupported());
    }
    Ok(Attributes {
        owner: meta.uid(),
        group: meta.gid(),
        provenance: provenance(file, meta)?,
    })
}

fn unsupported() -> io::Error {
    io::ErrorKind::Unsupported.into()
}

#[cfg(target_os = "linux")]
fn provenance(file: &File, _meta: &Metadata) -> io::Result<Vec<u8>> {
    // Linux exposes access ACLs as system.posix_acl_access attributes.
    // SAFETY: a zero-capacity query does not dereference the buffer.
    let n = unsafe { libc::flistxattr(file.as_raw_fd(), std::ptr::null_mut(), 0) };
    match n {
        0 => Ok(Vec::new()),
        -1 => Err(io::Error::last_os_error()),
        _ => Err(unsupported()),
    }
}

#[cfg(target_os = "macos")]
fn provenance(file: &File, meta: &Metadata) -> io::Result<Vec<u8>> {
    use std::os::macos::fs::MetadataExt as _;
    if meta.st_flags() != 0 {
        return Err(unsupported());
    }
    unsafe extern "C" {
        fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> *mut libc::c_void;
        fn acl_free(acl: *mut libc::c_void) -> libc::c_int;
    }
    const ACL_TYPE_EXTENDED: libc::c_int = 0x100;
    let fd = file.as_raw_fd();
    // SAFETY: fd is borrowed for the call. A non-null ACL is owned by us.
    let acl = unsafe { acl_get_fd_np(fd, ACL_TYPE_EXTENDED) };
    if !acl.is_null() {
        unsafe { acl_free(acl) };
        return Err(unsupported());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() != Some(libc::ENOENT) {
        return Err(error);
    }
    let mut names = [0u8; 256];
    // SAFETY: the kernel receives the exact size of our writable buffer.
    let n = unsafe { libc::flistxattr(fd, names.as_mut_ptr().cast(), names.len(), 0) };
    if n == 0 {
        return Ok(Vec::new());
    }
    if n < 0 || &names[..n as usize] != b"com.apple.provenance\0" {
        // Includes resource forks, tags, Finder metadata and quarantine.
        return Err(unsupported());
    }
    let mut value = [0u8; 128];
    // SAFETY: fd and the terminated name are valid, with a bounded output.
    let n = unsafe {
        libc::fgetxattr(
            fd,
            c"com.apple.provenance".as_ptr(),
            value.as_mut_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    if n <= 0 {
        return Err(unsupported());
    }
    Ok(value[..n as usize].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::worktree::{Contents, inspect, replace};
    use std::ffi::CStr;
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new(label: &str) -> Self {
            let root = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("fibo-worktree-{label}-{}", std::process::id()));
            fs::create_dir(&root).unwrap();
            let path = root.join("a");
            fs::write(&path, b"reviewed").unwrap();
            fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
            Self(root)
        }
        fn data(&self) -> (Vec<u8>, u32, u64, std::time::SystemTime) {
            let path = self.0.join("a");
            let meta = fs::metadata(&path).unwrap();
            (
                fs::read(&path).unwrap(),
                meta.mode() & 0o7777,
                meta.ino(),
                meta.modified().unwrap(),
            )
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn next() -> Contents {
        Contents {
            bytes: b"restored".to_vec(),
            mode: 0o600,
            attributes: None,
        }
    }

    fn xattr_roundtrip(name: &CStr, label: &str) {
        let d = Fixture::new(label);
        let seen = inspect(&d.0, "a", 128).unwrap();
        let file = File::open(d.0.join("a")).unwrap();
        let fd = file.as_raw_fd();
        let bytes = b"fixture";
        #[cfg(target_os = "macos")]
        let set =
            unsafe { libc::fsetxattr(fd, name.as_ptr(), bytes.as_ptr().cast(), bytes.len(), 0, 0) };
        #[cfg(target_os = "linux")]
        let set =
            unsafe { libc::fsetxattr(fd, name.as_ptr(), bytes.as_ptr().cast(), bytes.len(), 0) };
        assert_eq!(set, 0, "{}", io::Error::last_os_error());
        let before = d.data();
        assert_eq!(
            inspect(&d.0, "a", 128).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            replace(&d.0, "a", &seen, Some(&next()), None)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Unsupported
        );
        let mut value = [0u8; 7];
        #[cfg(target_os = "macos")]
        let size = unsafe {
            libc::fgetxattr(
                fd,
                name.as_ptr(),
                value.as_mut_ptr().cast(),
                value.len(),
                0,
                0,
            )
        };
        #[cfg(target_os = "linux")]
        let size =
            unsafe { libc::fgetxattr(fd, name.as_ptr(), value.as_mut_ptr().cast(), value.len()) };
        assert_eq!((d.data(), size, value), (before, 7, *bytes));
    }

    #[test]
    fn a_real_xattr_added_after_preview_prevents_data_or_attribute_loss() {
        xattr_roundtrip(c"user.fibo.test", "xattr");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_resource_fork_is_never_dropped() {
        xattr_roundtrip(c"com.apple.ResourceFork", "resource-fork");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_acl_added_after_restore_survives_refused_undo() {
        let d = Fixture::new("acl");
        let seen = inspect(&d.0, "a", 128).unwrap();
        let restored = replace(&d.0, "a", &seen, Some(&next()), None).unwrap();
        let path = d.0.join("a");
        let command = std::process::Command::new("chmod")
            .args(["+a", "everyone allow read"])
            .arg(&path)
            .output()
            .unwrap();
        assert_eq!(
            (command.status.code(), command.stdout, command.stderr),
            (Some(0), vec![], vec![])
        );
        let before = d.data();
        let listing = || {
            std::process::Command::new("ls")
                .arg("-le")
                .arg(&path)
                .output()
                .unwrap()
                .stdout
        };
        let acl = listing();
        let old = seen.image.unwrap().contents;
        assert_eq!(
            replace(&d.0, "a", &restored, Some(&old), None)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!((d.data(), listing()), (before, acl));
    }

    #[test]
    fn new_permissions_reject_confirmation_and_special_mode_bits_are_unsupported() {
        let d = Fixture::new("mode");
        let seen = inspect(&d.0, "a", 128).unwrap();
        let path = d.0.join("a");
        fs::set_permissions(&path, Permissions::from_mode(0o640)).unwrap();
        let before = d.data();
        assert_eq!(
            replace(&d.0, "a", &seen, Some(&next()), None)
                .unwrap_err()
                .to_string(),
            "the file changed after it was reviewed"
        );
        assert_eq!(d.data(), before);
        fs::set_permissions(&path, Permissions::from_mode(0o4600)).unwrap();
        let special = d.data();
        assert_eq!(
            inspect(&d.0, "a", 128).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(d.data(), special);
    }
}
