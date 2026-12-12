//! Worktree changes deliberately never follow symlinks or write through hard links.
//! A confirmation is for a particular file in a particular parent, including absence.
use super::FileId;
use std::path::Path;
use std::time::SystemTime;

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod metadata;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attributes {
    group: u32,
    provenance: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contents {
    pub bytes: Vec<u8>,
    pub mode: u32,
    /// None only for a missing file recreated from a plain Git blob.
    pub attributes: Option<Attributes>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub contents: Contents,
    pub id: FileId,
    pub modified: SystemTime,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub parent: FileId,
    pub image: Option<Image>,
}

pub const SUPPORTED: bool = cfg!(any(target_os = "macos", target_os = "linux"));

/// Accept only one literal, unambiguous name under this worktree.
pub fn valid_path(relative: &str) -> bool {
    !relative.contains(['\\', '\u{fffd}'])
        && !relative.chars().any(char::is_control)
        && relative
            .split('/')
            .all(|s| !matches!(s, "" | "." | "..") && !s.eq_ignore_ascii_case(".git"))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod unix;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub use unix::{inspect, replace};

// Refuse writes on systems where we cannot hold a directory and exchange two
// entries atomically. The original read-only views are still available.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn inspect(_root: &Path, _relative: &str, _limit: usize) -> std::io::Result<State> {
    Err(std::io::ErrorKind::Unsupported.into())
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn replace(
    _root: &Path,
    _relative: &str,
    _expected: &State,
    _next: Option<&Contents>,
    _trash: Option<&Path>,
) -> std::io::Result<State> {
    Err(std::io::ErrorKind::Unsupported.into())
}
