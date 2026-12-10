//! This machine's clipboard as programs here leave it, so a window on another machine
//! working in a terminal here can have what they copy. macOS only for now: elsewhere both
//! answer None.
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "other.rs")]
mod imp;

/// A number that changes whenever anything is copied here; None where it can't be read.
pub fn change_count() -> Option<i64> {
    imp::change_count()
}
/// The text on the clipboard; None for none (an image only, say) or where it can't be read.
pub fn text() -> Option<String> {
    imp::text()
}
