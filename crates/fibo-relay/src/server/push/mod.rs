//! Opt-in Expo delivery for authenticated, currently registered v4 agents. No
//! phone-facing HTTP endpoint. Neither slow HTTPS nor receipt checks block the tunnel.
use super::{routes::RouteHit, Agent, Config, Frame, Relay};
use fibo_remote::{
    ops::push::{valid_project, Delivery, TTL},
    wire::PUSH_PROTOCOL,
};
use std::{
    collections::VecDeque,
    future::Future,
    io,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Semaphore;

mod expo;
#[cfg(test)]
mod tests;

const MAX_PENDING: usize = 1024;
const RECEIPT_DELAY: Duration = Duration::from_secs(15 * 60);

pub struct Service {
    clock: fn() -> u64,
    project: String,
    client: expo::Client,
    recent: Mutex<VecDeque<Sent>>,
    pending: Arc<Semaphore>,
    sending: Semaphore,
    receipts: Semaphore,
    checking: Semaphore,
}

impl std::fmt::Debug for Service {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("PushService(..)")
    }
}

impl Config {
    /// A relay open to arbitrary machine registrations never advertises push.
    pub fn configure_push(
        &mut self,
        project: Option<String>,
        access: Option<String>,
    ) -> io::Result<()> {
        self.push = None;
        if project.is_none() && access.is_none() {
            return Ok(());
        }
        let invalid = || {
            io::Error::new(io::ErrorKind::InvalidInput,
            "Expo push needs a private relay registration key, project UUID and Expo access token")
        };
        if self.key.as_deref().is_none_or(|k| k.trim().is_empty()) {
            return Err(invalid());
        }
        let project = project.filter(|id| valid_project(id)).ok_or_else(invalid)?;
        let client = access
            .as_deref()
            .and_then(expo::Client::new)
            .ok_or_else(invalid)?;
        self.push = Some(Arc::new(Service {
            clock: now,
            project,
            client,
            recent: Mutex::default(),
            pending: Arc::new(Semaphore::new(MAX_PENDING)),
            sending: Semaphore::new(16),
            // Several admission windows can coexist during Expo's recommended 15-minute delay.
            receipts: Semaphore::new(8 * MAX_PENDING),
            checking: Semaphore::new(4),
        }));
        Ok(())
    }

    pub(super) fn service(&self, proto: u32) -> Option<&Arc<Service>> {
        if proto != PUSH_PROTOCOL || self.key.as_deref().is_none_or(|k| k.trim().is_empty()) {
            return None;
        }
        self.push.as_ref()
    }
}

struct Sent {
    at: u64,
    owner: String,
    route: String,
    id: String,
    cancelled: bool,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Relay {
    /// Receipts outlive a socket. The currently authenticated connection must still own
    /// the original route. Its worker checks the notice's enrollment revision in turn.
    pub(super) fn invalidate_destination(&self, owner: &str, route: &str, notice: String) {
        let agents = self.agents.lock().unwrap_or_else(|e| e.into_inner());
        let Some(current) = agents.get(owner) else {
            return;
        };
        if self.config.service(current.proto).is_none() {
            return;
        }
        let routes = self.routes.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(routes.lookup(route), RouteHit::Active(active) if active == owner) {
            current.send(&Frame::PushInvalid { notice });
        }
    }

    pub(super) fn owns(&self, owner: &str, agent: &Arc<Agent>, route: &str) -> bool {
        let agents = self.agents.lock().unwrap_or_else(|e| e.into_inner());
        if !agents
            .get(owner)
            .is_some_and(|current| Arc::ptr_eq(current, agent))
        {
            return false;
        }
        let routes = self.routes.lock().unwrap_or_else(|e| e.into_inner());
        matches!(routes.lookup(route), RouteHit::Active(current) if current == owner)
    }
}

impl Service {
    pub(super) fn ready(&self) -> Frame {
        Frame::PushReady {
            project: self.project.clone(),
        }
    }

    fn admit(&self, owner: &str, d: &Delivery, at: u64) -> bool {
        if !d.valid(&self.project, at) {
            return false;
        }
        let Ok(mut recent) = self.recent.lock() else {
            return false;
        };
        recent.retain(|item| at.saturating_sub(item.at) < TTL);
        let within_minute = || recent.iter().filter(|item| at.saturating_sub(item.at) < 60);
        if recent.len() >= MAX_PENDING
            || recent.iter().any(|item| item.id == d.notice)
            || within_minute().filter(|item| item.owner == owner).count() >= 60
            || within_minute().filter(|item| item.route == d.route).count() >= 12
        {
            return false;
        }
        recent.push_back(Sent {
            cancelled: false,
            at,
            owner: owner.into(),
            route: d.route.clone(),
            id: d.notice.clone(),
        });
        true
    }

    pub(super) fn cancel(&self, relay: &Relay, agent: &Arc<Agent>, owner: &str, notice: &str) {
        let Ok(mut recent) = self.recent.lock() else {
            return;
        };
        if let Some(item) = recent
            .iter_mut()
            .find(|item| item.id == notice && item.owner == owner)
        {
            if relay.owns(owner, agent, &item.route) {
                item.cancelled = true;
            }
        }
    }

    fn active(&self, owner: &str, notice: &str) -> bool {
        self.recent.lock().is_ok_and(|recent| {
            recent
                .iter()
                .any(|item| item.id == notice && item.owner == owner && !item.cancelled)
        })
    }

    /// A definite refusal can be retried within the remaining TTL. A lost HTTP reply
    /// could hide a successful send, so never repeat that notification.
    async fn send<F: Future<Output = expo::Result>>(
        &self,
        d: &Delivery,
        current: impl Fn() -> bool,
        clock: impl Fn() -> u64,
        mut post: impl FnMut(serde_json::Value) -> F,
    ) -> expo::Result {
        for delay in [0, 2, 8, 32] {
            if clock().saturating_add(delay) >= d.expires {
                return expo::Result::Failed;
            }
            if delay != 0 {
                tokio::time::sleep(Duration::from_secs(delay)).await;
            }
            let Ok(_permit) = self.sending.acquire().await else {
                return expo::Result::Failed;
            };
            let at = clock();
            if !current() || !d.valid(&self.project, at) {
                return expo::Result::Failed;
            }
            let result = post(expo::message(d, at)).await;
            if result != expo::Result::RefusedBusy {
                return result;
            }
        }
        expo::Result::Failed
    }

    async fn check<F: Future<Output = expo::Result>>(
        &self,
        mut receipt: impl FnMut() -> F,
    ) -> expo::Result {
        let Ok(_slot) = self.receipts.try_acquire() else {
            eprintln!("fibo-relay: push receipt capacity reached");
            return expo::Result::Failed;
        };
        for delay in [
            RECEIPT_DELAY,
            Duration::from_secs(30),
            Duration::from_secs(120),
            Duration::from_secs(300),
        ] {
            tokio::time::sleep(delay).await;
            let Ok(_permit) = self.checking.acquire().await else {
                return expo::Result::Failed;
            };
            match receipt().await {
                expo::Result::Pending | expo::Result::RefusedBusy => (),
                other => return other,
            }
        }
        expo::Result::Failed
    }

    pub(super) fn dispatch(
        self: &Arc<Self>,
        relay: &Arc<Relay>,
        agent: &Arc<Agent>,
        owner: &str,
        d: Delivery,
    ) {
        let Ok(slot) = self.pending.clone().try_acquire_owned() else {
            return;
        };
        if !relay.owns(owner, agent, &d.route) || !self.admit(owner, &d, (self.clock)()) {
            return;
        }
        let service = self.clone();
        let relay = Arc::downgrade(relay);
        let agent = Arc::downgrade(agent);
        let owner = owner.to_owned();
        tokio::spawn(async move {
            let current = || match (agent.upgrade(), relay.upgrade()) {
                (Some(agent), Some(relay)) => {
                    service.active(&owner, &d.notice) && relay.owns(&owner, &agent, &d.route)
                }
                _ => false,
            };
            let result = service
                .send(&d, current, service.clock, |body| service.client.send(body))
                .await;
            drop(slot);
            let route = d.route.clone();
            let notice = d.notice.clone();
            drop(d); // Never retain a delivery token during the receipt delay.
            let result = match result {
                expo::Result::Ticket(id) => service.check(|| service.client.receipt(&id)).await,
                other => other,
            };
            if result == expo::Result::Invalid {
                if let Some(relay) = relay.upgrade() {
                    relay.invalidate_destination(&owner, &route, notice);
                }
            }
        });
    }
}
