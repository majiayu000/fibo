//! Operating-system keychain access for plugin secrets.
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "other.rs")]
mod imp;

pub mod plugin;

pub use imp::{AVAILABLE, fetch, remove, store};

/// Why storing a value failed, before the caller presents a localized message.
#[derive(Debug)]
pub enum StoreError {
    Unsupported,
    Start(std::io::Error),
    Write(std::io::Error),
    Rejected(String),
    /// Longer than the tool takes in one command; `max` is in bytes. Nothing was changed.
    TooLong {
        max: usize,
    },
}
