//! The limits another machine's host reads there (its plugins' files and commands), for the
//! window attached to it: asked over the forward at most every `EVERY`, in the background,
//! and the last answer shown meanwhile. A host from before `Request::Quotas` answers with
//! an error, and the window shows its sessions' own readings as before.
use super::Host;
use fibo_core::agent::Agent;
use fibo_core::protocol::{Reply, Request};
use fibo_core::quota::Quota;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct Asked {
    request: u64,
    at: Option<Instant>,
    readings: Vec<(Agent, Quota)>,
}

impl Asked {
    fn begin(&mut self) -> Option<u64> {
        if self.at.is_some_and(|t| t.elapsed() < EVERY) {
            return None;
        }
        self.at = Some(Instant::now());
        self.request += 1;
        Some(self.request)
    }

    fn publish(&mut self, request: u64, readings: Vec<(Agent, Quota)>) {
        if self.at.is_some() && self.request == request {
            self.readings = readings;
        }
    }

    fn invalidate(&mut self) {
        self.at = None;
        self.readings.clear();
    }
}

impl Host {
    /// That machine's plugin readings, as its host last gave them; none for this machine,
    /// whose window reads its own.
    pub fn quotas(&self) -> Vec<(Agent, Quota)> {
        let Some(f) = &self.0 else { return vec![] };
        if f.stopped.load(Ordering::Acquire) {
            return vec![];
        }
        let mut seen = crate::sync::lock(&f.quotas);
        if let Some(request) = seen.begin() {
            let forward = f.clone();
            std::thread::spawn(move || {
                if let Ok(Reply::Quotas(readings)) = forward
                    .links
                    .deliver(&Request::Quotas, std::time::Duration::ZERO, |_| {
                        &Request::Quotas
                    })
                    .into_result()
                    && !forward.stopped.load(Ordering::Acquire)
                {
                    crate::sync::lock(&forward.quotas).publish(request, readings);
                }
            });
        }
        seen.readings.clone()
    }
    /// Asks again at the next draw: that machine's plugins just changed.
    pub fn ask_quotas_again(&self) {
        if let Some(f) = &self.0 {
            crate::sync::lock(&f.quotas).invalidate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retired_forward_cannot_reset_a_replacement_using_its_socket() {
        let forward = || {
            std::sync::Arc::new(super::super::Forward::new(
                crate::machines::Spec::new("far".into()),
                "/unused/quota/workbench.sock".into(),
                false,
            ))
        };
        let old = forward();
        {
            let mut seen = crate::sync::lock(&old.quotas);
            let request = seen.begin().unwrap();
            seen.publish(request, vec![(Agent::Claude, Quota::default())]);
        }
        old.stopped.store(true, Ordering::Release);
        let old = Host(Some(old));
        assert!(
            old.quotas().is_empty(),
            "a retired source is no longer visible"
        );
        let replacement = forward();
        {
            let mut seen = crate::sync::lock(&replacement.quotas);
            let request = seen.begin().unwrap();
            seen.publish(request, vec![(Agent::Codex, Quota::default())]);
        }
        old.ask_quotas_again();
        let mut seen = crate::sync::lock(&replacement.quotas);
        assert_eq!(seen.begin(), None, "new request already completed");
        assert_eq!(seen.readings[0].0, Agent::Codex);
    }

    #[test]
    fn a_late_rpc_cannot_replace_a_newer_quota_response() {
        let mut asked = Asked::default();
        let old = asked.begin().unwrap();
        assert_eq!(asked.begin(), None);
        asked.invalidate();
        let new = asked.begin().unwrap();
        asked.publish(new, vec![(Agent::Codex, Quota::default())]);
        asked.publish(old, vec![(Agent::Claude, Quota::default())]);
        assert_eq!(asked.readings[0].0, Agent::Codex);

        asked.invalidate();
        asked.publish(new, vec![(Agent::Codex, Quota::default())]);
        assert!(asked.readings.is_empty());
    }
}
