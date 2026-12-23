//! Making a picture smaller with what the system has, so no image library is needed for it.
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "other.rs")]
mod imp;
use std::path::Path;
use std::process::Command;

/// A command that writes the picture at `from` to `to` as a JPEG, with its longer side
/// `longest` pixels when given (a smaller picture grows to it, so ask only when it is too
/// large). None where the system has no such program.
pub fn jpeg_command(from: &Path, to: &Path, longest: Option<u32>) -> Option<Command> {
    imp::jpeg_command(from, to, longest)
}
