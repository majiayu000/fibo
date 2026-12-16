use std::os::fd::{AsFd, AsRawFd};

/// Which file standard error is, if it is one.
pub fn stderr_id() -> Option<crate::fs::FileId> {
    let owned = std::io::stderr().as_fd().try_clone_to_owned().ok()?;
    crate::fs::open_file_id(&std::fs::File::from(owned)).ok()
}

/// dup2 closes what descriptor 2 was: nothing to keep.
pub fn point_stderr_at(file: &std::fs::File) -> Option<std::fs::File> {
    // SAFETY: both descriptors are open; dup2 only replaces descriptor 2.
    unsafe {
        libc::dup2(file.as_raw_fd(), libc::STDERR_FILENO);
    }
    None
}
