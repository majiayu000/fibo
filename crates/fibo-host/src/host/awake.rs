//! Keeps this computer from sleeping by itself while `fibo_core::awake` says so, for a user
//! who switched that on (docs/decisions/2026-12-23-keep-awake.md). The host does it because
//! the window may be closed.
//!
//! One thread holds at most one [`Awake`], on a lease it renews: the system lets go by itself
//! when this process ends in any way or stops renewing. A host taking over starts this only
//! after the one before it has exited, so two never hold. Switched off, the thread sleeps.
use super::*;
use fibo_core::awake::{wanted, AwakeStatus, Seen};
use fibo_platform::awake::{on_external_power, Awake, SUPPORTED};
use std::sync::mpsc::RecvTimeoutError;

/// Between two looks: at the wall socket, which nothing announces here, and the clock.
const LOOK_AGAIN: Duration = Duration::from_secs(60);
const LEASE: Duration = Duration::from_secs(180);

#[derive(Default)]
pub(super) struct Keeper {
    wake: Option<SyncSender<()>>,
}

impl Host {
    /// Called with every status the windows get: what it depends on may have changed.
    pub(super) fn poke_keeper(&self) {
        let on = self.workspace.settings.keep_awake;
        if on || (self.recognition.keep_awake.as_ref()).is_some_and(|a| a.held.is_some()) {
            if let Some(tx) = &self.keeper.wake {
                let _ = tx.try_send(());
            }
        }
    }
}

/// The computer, so a test can unplug it.
trait Machine {
    type Held;
    fn external_power(&self) -> bool;
    fn hold(&self) -> io::Result<Self::Held>;
    fn renew(&self, held: &Self::Held) -> io::Result<()>;
}
struct Real;
impl Machine for Real {
    type Held = Awake;
    fn external_power(&self) -> bool {
        on_external_power()
    }
    fn hold(&self) -> io::Result<Awake> {
        Awake::hold("Fibo: a session waits for you or is due soon", LEASE)
    }
    fn renew(&self, held: &Awake) -> io::Result<()> {
        held.renew(LEASE)
    }
}

pub(super) fn start(shared: &Shared) -> io::Result<()> {
    if !SUPPORTED {
        return Ok(());
    }
    let (tx, rx) = sync_channel(1);
    {
        let mut host = lock(shared)?;
        host.recognition.keep_awake = Some(AwakeStatus::default());
        host.keeper.wake = Some(tx);
        host.poke_keeper();
    }
    let weak = Arc::downgrade(shared);
    thread::spawn(move || {
        let mut watch = Watch::new(Real);
        let mut again = false;
        loop {
            let woken = if again {
                rx.recv_timeout(LOOK_AGAIN)
            } else {
                rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            if woken == Err(RecvTimeoutError::Disconnected) {
                return;
            }
            // A burst of changes is one reason to look.
            thread::sleep(Duration::from_millis(300));
            let _ = rx.try_recv();
            let Some(shared) = weak.upgrade() else {
                return;
            };
            again = watch
                .look(&shared, fibo_core::time::now())
                .unwrap_or_else(|e| {
                    log::warn!("keep awake: {e}");
                    watch.held = None;
                    true
                });
        }
    });
    Ok(())
}

struct Watch<M: Machine> {
    machine: M,
    held: Option<M::Held>,
    seen: Seen,
}

impl<M: Machine> Watch<M> {
    fn new(machine: M) -> Self {
        Self {
            machine,
            held: None,
            seen: Seen::new(),
        }
    }

    /// Holds, renews or lets go, and says so to the windows. Whether time alone can change
    /// the answer, so it has to look again without being told.
    fn look(&mut self, shared: &Shared, now: u64) -> io::Result<bool> {
        let (want, again) = {
            let host = lock(shared)?;
            if host.workspace.settings.keep_awake {
                let w = host.snapshot();
                let want = wanted(&w, &host.recognition.first_asks(), &mut self.seen, now);
                let later = (w.scheduled.iter().flat_map(|all| all.values()))
                    .any(|e| e.waiting() && !e.missed());
                let again = want.is_some() || later;
                (want, again)
            } else {
                self.seen.clear();
                (None, false)
            }
        };
        let want = want.filter(|_| self.machine.external_power());
        // Renewing fails once the lease ran out, as while this computer slept with its lid
        // closed. The old one goes before a new one is taken.
        let machine = &self.machine;
        self.held = (self.held.take()).filter(|h| want.is_some() && machine.renew(h).is_ok());
        if want.is_some() && self.held.is_none() {
            self.held = Some(machine.hold()?);
        }
        let mut host = lock(shared)?;
        let status = Some(AwakeStatus { held: want });
        if host.recognition.keep_awake != status {
            log::info!("keep awake: {status:?}");
            host.recognition.keep_awake = status;
            host.publish_status()?;
        }
        Ok(again)
    }
}

#[cfg(test)]
#[path = "awake_tests.rs"]
mod tests;
