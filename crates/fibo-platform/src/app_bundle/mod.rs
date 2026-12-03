//! Replacing the installed app with a downloaded release: fetching, unpacking, reading and
//! checking a bundle with the tools the system ships. macOS replaces its own bundle; Windows
//! downloads the release's installer and runs it over the install once the window has quit
//! (`INSTALLER`); Linux only checks for a newer version and points at the release page
//! (`PAGE_ONLY`); elsewhere `SUPPORTED` is false and every call says so.
use std::path::{Path, PathBuf};

#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(
    not(any(target_os = "macos", windows, target_os = "linux")),
    path = "other.rs"
)]
mod imp;

/// Whether an app here can update itself in place.
pub const SUPPORTED: bool = imp::SUPPORTED;
/// Whether an update here is the release's installer run over the install
/// (`install_after_exit`) rather than a bundle swapped in place.
pub const INSTALLER: bool = imp::INSTALLER;
/// Whether this app cannot install an update at all but can still check for one (`fetch`)
/// and send the user to the release page: a system package manager owns the install.
pub const PAGE_ONLY: bool = imp::PAGE_ONLY;

/// Where downloads wait to be checked.
pub fn cache_dir() -> Option<PathBuf> {
    imp::cache_dir()
}

/// A small document over `https` (and `http` when `allow_http`), at most `max` bytes.
pub fn fetch(url: &str, allow_http: bool, max: u64) -> Result<Vec<u8>, String> {
    imp::fetch(url, allow_http, max)
}

/// A file over `https` (and `http` when `allow_http`), at most `max` bytes, written to `to`.
pub fn download(url: &str, to: &Path, allow_http: bool, max: u64) -> Result<(), String> {
    imp::download(url, to, allow_http, max)
}

/// Unpacks an app archive (`ditto -c -k --keepParent`) into the directory `into`.
pub fn unzip(zip: &Path, into: &Path) -> Result<(), String> {
    imp::unzip(zip, into)
}

/// One string of the bundle's Info.plist, e.g. `CFBundleIdentifier`.
pub fn info(app: &Path, key: &str) -> Result<String, String> {
    imp::info(app, key)
}

/// The whole bundle's signature is intact (`codesign --verify --deep --strict`) and was issued
/// by Apple to a Developer ID of `team`.
pub fn verify_signature(app: &Path, team: &str) -> Result<(), String> {
    imp::verify_signature(app, team)
}

/// The Team ID of the certificate the bundle is signed with.
pub fn team_id(app: &Path) -> Result<String, String> {
    imp::team_id(app)
}

/// Gatekeeper's verdict on running it (`spctl --assess`); the error carries its words.
pub fn assess(app: &Path) -> Result<(), String> {
    imp::assess(app)
}

/// Whether `a` and `b` belong to the same account.
pub fn same_owner(a: &Path, b: &Path) -> std::io::Result<bool> {
    imp::same_owner(a, b)
}

/// Moves the verified staging directory into the installed path. On macOS,
/// exchanging the two entries is atomic; the replaced app stays in staging.
pub fn exchange(installed: &Path, staged: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        imp::exchange(installed, staged)
    }
    #[cfg(not(target_os = "macos"))]
    {
        use std::{fs, io};
        // These platforms ship a separate installer or only offer a release page.
        // The portable bundle fixtures still exercise replacement on their own volume.
        let name = installed.file_name().unwrap_or_default().to_string_lossy();
        let retired = installed.with_file_name(format!(".{name}.retired"));
        let _ = fs::remove_dir_all(&retired);
        fs::rename(installed, &retired)?;
        if let Err(error) = fs::rename(staged, installed) {
            return match fs::rename(&retired, installed) {
                Ok(()) => Err(error),
                Err(back) => Err(io::Error::other(format!(
                    "{error}; the previous bundle remains at {}: {back}",
                    retired.display()
                ))),
            };
        }
        let _ = fs::remove_dir_all(retired);
        Ok(())
    }
}

/// Where Homebrew keeps its casks, most likely first.
pub fn homebrew_prefixes() -> Vec<PathBuf> {
    imp::homebrew_prefixes()
}

/// Once process `pid` has ended: stops what still runs from `dir`'s programs (the host), runs
/// `installer` silently over `dir`, deletes it, then starts `dir`'s window with `args`, the new
/// version or, when the installer failed, the old one. Only where `INSTALLER` is true.
pub fn install_after_exit(
    pid: u32,
    installer: &Path,
    dir: &Path,
    args: impl Iterator<Item = std::ffi::OsString>,
) -> std::io::Result<()> {
    imp::install_after_exit(pid, installer, dir, args.collect())
}
