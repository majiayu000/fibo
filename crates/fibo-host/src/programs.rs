//! Programs the user installed, found from the host: an App started from Finder has only the
//! system's minimal PATH, without brew's folders where `gh`, `ffmpeg` and the like live.
use std::ffi::OsString;
use std::path::PathBuf;

/// Brew's folders (Apple silicon, Intel).
const MORE_PATHS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin"];

/// The host's PATH with brew's folders after it, for a program and what it runs in turn.
pub(crate) fn path() -> OsString {
    let own = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::env::split_paths(&own).chain(MORE_PATHS.iter().map(PathBuf::from));
    std::env::join_paths(dirs).unwrap_or(own)
}

/// A program on `path()`.
pub(crate) fn find(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&path())
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}
