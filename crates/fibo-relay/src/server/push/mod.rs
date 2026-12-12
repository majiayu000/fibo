//! Opt-in Expo delivery for authenticated, currently registered v4 agents. No
//! phone-facing HTTP endpoint. Neither slow HTTPS nor receipt checks block the tunnel.
use super::{routes::RouteHit, Agent, Config, Frame, Relay};
use fibo_remote::{
    ops::push::{valid_project, Delivery, TTL},
    wire::PUSH_PROTOCOL,
};
use std::{
    collections::VecDeque,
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
    project: String,
    client: expo::Client,
    recent: Mutex<VecDeque<Sent>>,
    pending: Arc<Semaphore>,
    sending: Arc<Semaphore>,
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
            project,
            client,
            recent: Mutex::default(),
            pending: Arc::new(Semaphore::new(MAX_PENDING)),
            sending: Arc::new(Semaphore::new(16)),
        }));
        Ok(())
    }

    pub(super) fn service(&self, proto: u32) -> Option<&Arc<Service>> {
        if proto < PUSH_PROTOCOL || self.key.as_deref().is_none_or(|k| k.trim().is_empty()) {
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
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Relay {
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
            at,
            owner: owner.into(),
            route: d.route.clone(),
            id: d.notice.clone(),
        });
        true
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
        if !relay.owns(owner, agent, &d.route) || !self.admit(owner, &d, now()) {
            return;
        }
        let service = self.clone();
        let relay = Arc::downgrade(relay);
        let agent = Arc::downgrade(agent);
        let owner = owner.to_owned();
        tokio::spawn(async move {
            let _slot = slot;
            let current = |route: &str| {
                let agent = agent.upgrade()?;
                relay
                    .upgrade()?
                    .owns(&owner, &agent, route)
                    .then_some(agent)
            };
            let Ok(permit) = service.sending.acquire().await else {
                return;
            };
            let at = now();
            if current(&d.route).is_none() || !d.valid(&service.project, at) {
                return;
            }
            let payload = expo::message(&d, at);
            let Delivery { route, notice, .. } = d;
            let result = service.client.send(payload).await;
            drop(permit);
            let result = match result {
                expo::Result::Ticket(id) => {
                    tokio::time::sleep(RECEIPT_DELAY).await;
                    let Ok(_permit) = service.sending.acquire().await else {
                        return;
                    };
                    service.client.receipt(&id).await
                }
                other => other,
            };
            if result == expo::Result::Invalid {
                if let Some(agent) = current(&route) {
                    agent.send(&Frame::PushInvalid { notice });
                }
            }
        });
    }
}
