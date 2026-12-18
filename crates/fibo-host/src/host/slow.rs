//! Slow requests and lock waits in the host log (docs/decisions/2026-12-16-logging.md §7), so
//! a moment the window stalled has a line to match it. The 11-16 lost keys were a global lock
//! held 0.2–0.37 s by session association; nothing in the log said so.
use std::fmt::Write;
use std::time::{Duration, Instant};

/// A request that took this long gets an info line; ten times this, a warning.
pub(super) const SLOW_REQUEST: Duration = Duration::from_millis(500);
/// Waiting this long for the state lock gets a warning.
pub(super) const SLOW_LOCK: Duration = Duration::from_millis(200);

/// A request's variant, never its fields: they carry typed text and paths.
pub(super) fn name(request: &impl std::fmt::Debug) -> String {
    /// Keeps the leading identifier and stops the formatting there.
    struct Name(String);
    impl Write for Name {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            for c in s.chars() {
                if !(c.is_alphanumeric() || c == '_') {
                    return Err(std::fmt::Error);
                }
                self.0.push(c);
            }
            Ok(())
        }
    }
    let mut out = Name(String::new());
    let _ = write!(out, "{request:?}");
    out.0
}

pub(super) fn request(name: &str, started: Instant) {
    let took = started.elapsed();
    if took >= SLOW_REQUEST * 10 {
        log::warn!("request {name} took {} ms", took.as_millis());
    } else if took >= SLOW_REQUEST {
        log::info!("request {name} took {} ms", took.as_millis());
    }
}

/// Rounded to 100 ms, so a lock that keeps stalling the same place folds into one line
/// and a count.
pub(super) fn lock_wait(waited: Duration, at: &std::panic::Location) {
    if waited >= SLOW_LOCK {
        let tenths = (waited.as_millis() + 50) / 100;
        log::warn!(
            "waited ~{} ms for a lock at {}:{}",
            tenths * 100,
            at.file(),
            at.line()
        );
    }
}

#[cfg(test)]
mod tests {
    #[derive(Debug)]
    #[allow(dead_code)]
    enum Request {
        Workspace,
        SendText { id: String, text: String },
        Modes(u8),
    }

    #[test]
    fn a_request_is_named_by_its_variant_alone() {
        assert_eq!(super::name(&Request::Workspace), "Workspace");
        let typed = Request::SendText {
            id: "t".into(),
            text: "my password".into(),
        };
        assert_eq!(super::name(&typed), "SendText");
        assert_eq!(super::name(&Request::Modes(1)), "Modes");
    }
}
