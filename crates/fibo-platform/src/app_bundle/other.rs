//! Systems whose app is not replaced by itself.
use std::path::{Path, PathBuf};

pub const INSTALLER: bool = false;
pub const PAGE_ONLY: bool = false;
pub const SUPPORTED: bool = false;

fn no() -> &'static str {
    bi!(
        "这个系统上不能自动更新",
        "Automatic updates are not supported on this system"
    )
}

pub fn cache_dir() -> Option<PathBuf> {
    None
}
pub fn fetch(_: &str, _: bool, _: u64) -> Result<Vec<u8>, String> {
    Err(no().into())
}
pub fn download(_: &str, _: &Path, _: bool, _: u64) -> Result<(), String> {
    Err(no().into())
}
pub fn unzip(_: &Path, _: &Path) -> Result<(), String> {
    Err(no().into())
}
pub fn info(_: &Path, _: &str) -> Result<String, String> {
    Err(no().into())
}
pub fn verify_signature(_: &Path, _: &str) -> Result<(), String> {
    Err(no().into())
}
pub fn team_id(_: &Path) -> Result<String, String> {
    Err(no().into())
}
pub fn assess(_: &Path) -> Result<(), String> {
    Err(no().into())
}
pub fn same_owner(_: &Path, _: &Path) -> std::io::Result<bool> {
    Ok(true)
}
pub fn homebrew_prefixes() -> Vec<PathBuf> {
    Vec::new()
}

pub fn install_after_exit(
    _: u32,
    _: &Path,
    _: &Path,
    _: Vec<std::ffi::OsString>,
) -> std::io::Result<()> {
    Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
}
