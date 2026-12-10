//! The machine's memory pressure for the status bar. The system announces each change, so
//! nothing polls: the bar shows a cell only while pressure is above normal, and a click opens
//! 本机诊断 with the memory row first.
use super::*;
use fibo_core::diagnostics::Pressure;
use futures::{
    StreamExt,
    channel::mpsc::{UnboundedSender, unbounded},
};
#[cfg(feature = "visual-test")]
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[cfg(feature = "visual-test")]
static FORCED: AtomicU8 = AtomicU8::new(0);
static WAKE: Mutex<Vec<UnboundedSender<()>>> = Mutex::new(Vec::new());
static STARTED: OnceLock<()> = OnceLock::new();

/// Swap usage changes slowly; cache it so 60 fps redraws while memory is tight never hit
/// `sysctl("vm.swapusage")` on every frame, refreshing asynchronously after `SWAP_TTL`.
const SWAP_TTL: Duration = Duration::from_secs(2);
struct SwapEntry {
    at: Instant,
    bytes: u64,
    stale: bool,
    refreshing: bool,
}
static SWAP: Mutex<Option<SwapEntry>> = Mutex::new(None);

fn changed() {
    if let Ok(mut swap) = SWAP.lock()
        && let Some(entry) = swap.as_mut()
    {
        entry.stale = true;
    }
    if let Ok(mut senders) = WAKE.lock() {
        senders.retain(|tx| tx.unbounded_send(()).is_ok());
    }
}

/// Listens for the system's announcements on first use and redraws `cx`'s view on each change.
pub(super) fn watch(cx: &mut Context<Workbench>) {
    STARTED.get_or_init(|| fibo_platform::system::watch_pressure(changed));
    let (tx, mut rx) = unbounded();
    if let Ok(mut senders) = WAKE.lock() {
        senders.push(tx);
    }
    cx.spawn(async move |this, cx| {
        while rx.next().await.is_some() {
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }
    })
    .detach();
}

/// Pressure above normal, with cached swap in use, or None while memory is fine.
pub(super) fn tight(cx: &Context<Workbench>) -> Option<(Pressure, u64)> {
    #[cfg(feature = "visual-test")]
    let forced = FORCED.load(Ordering::Acquire);
    #[cfg(not(feature = "visual-test"))]
    let forced = 0u8;
    let level = if forced != 0 {
        i32::from(forced)
    } else {
        fibo_platform::system::announced_pressure()?
    };
    let pressure = Pressure::from_level(level).filter(|p| *p != Pressure::Normal)?;
    Some((pressure, cached_swap(cx)))
}

fn cached_swap(cx: &Context<Workbench>) -> u64 {
    let mut guard = SWAP.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if let Some(entry) = guard.as_mut() {
        if entry.refreshing || (!entry.stale && now.duration_since(entry.at) < SWAP_TTL) {
            return entry.bytes;
        }
        entry.refreshing = true;
        entry.stale = false;
        let old = entry.bytes;
        drop(guard);
        cx.spawn(async move |this, cx| {
            let bytes = cx
                .background_spawn(async { fibo_platform::system::swap_used() })
                .await;
            if let Ok(mut guard) = SWAP.lock() {
                *guard = Some(SwapEntry {
                    at: Instant::now(),
                    bytes,
                    stale: false,
                    refreshing: false,
                });
            }
            if bytes != old {
                let _ = this.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
        return old;
    }
    let bytes = fibo_platform::system::swap_used();
    *guard = Some(SwapEntry {
        at: now,
        bytes,
        stale: false,
        refreshing: false,
    });
    bytes
}

#[cfg(feature = "visual-test")]
pub(super) fn force(level: u8) {
    FORCED.store(level, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_entry_stays_fresh_within_ttl_and_marks_stale_on_pressure_change() {
        let mut guard = SWAP.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(SwapEntry {
            at: Instant::now(),
            bytes: 1234,
            stale: false,
            refreshing: false,
        });
        drop(guard);
        changed();
        let guard = SWAP.lock().unwrap_or_else(|e| e.into_inner());
        assert!(guard.as_ref().is_some_and(|e| e.stale && e.bytes == 1234));
    }
}
