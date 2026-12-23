//! Keeping the computer from going to sleep because nobody touches it. Only that sleep: the
//! display still turns off, and closing the lid or choosing Sleep still puts it to sleep.
use std::io;
use std::time::Duration;

#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "other.rs")]
mod imp;

/// Whether this system can be asked at all. Where it is false, [`Awake::hold`] fails.
pub const SUPPORTED: bool = imp::SUPPORTED;

/// The computer stays awake while this lives. The system itself lets go when the process
/// ends, however it ends, and when a lease runs out unrenewed, so a process that hangs
/// cannot hold on.
#[derive(Debug)]
pub struct Awake(imp::Held);

impl Awake {
    /// `why` is what the system lists it under, for whoever asks what keeps it awake.
    pub fn hold(why: &str, lease: Duration) -> io::Result<Self> {
        imp::Held::new(why, lease).map(Self)
    }
    /// Counts the lease from now again. An error means it had already run out.
    pub fn renew(&self, lease: Duration) -> io::Result<()> {
        self.0.renew(lease)
    }
}

/// Whether the computer runs from the wall now. False when the system does not say.
pub fn on_external_power() -> bool {
    imp::on_external_power()
}
