use std::os::windows::io::{AsHandle, AsRawHandle};
use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, SetStdHandle};

/// Which file standard error is, if it is one.
pub fn stderr_id() -> Option<crate::fs::FileId> {
    let owned = std::io::stderr().as_handle().try_clone_to_owned().ok()?;
    crate::fs::open_file_id(&std::fs::File::from(owned)).ok()
}

/// std reads the handle on every write, so this moves `eprintln!` too. The handle given is
/// a duplicate the caller keeps while it is standard error: dropping the one returned by
/// the next call closes this one, so moving the log many times leaks nothing.
pub fn point_stderr_at(file: &std::fs::File) -> Option<std::fs::File> {
    let copy = file.try_clone().ok()?;
    // SAFETY: the handle is open, and `copy` keeps it so while it is standard error.
    if unsafe { SetStdHandle(STD_ERROR_HANDLE, copy.as_raw_handle()) } == 0 {
        return None;
    }
    Some(copy)
}
