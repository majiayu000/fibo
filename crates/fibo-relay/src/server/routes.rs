//! Per-agent route ownership, lease retention across sleep/reconnects, and cross-agent
//! isolation for `routes`, `revoked`, and `retired` token hashes.
use fibo_remote::wire;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Default TTL a sleeping machine's route ownership stays protected against hijacking
/// or cross-agent `4401 UNPAIRED` revocation.
pub const DEFAULT_ROUTE_LEASE_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
/// Upper bound on retained route leases so churn cannot grow memory unboundedly.
const MAX_LEASES: usize = 65_536;

#[derive(Debug, Clone)]
struct Lease {
    owner: String,
    expires: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RouteHit {
    /// Route currently served by this online machine's `token_hash`.
    Active(String),
    /// Route explicitly revoked by its owning machine.
    Revoked,
    /// Legacy machine token retired by its owning machine.
    Retired,
    /// Not currently served or revoked.
    None,
}

#[derive(Default)]
pub(super) struct RouteTable {
    routes: HashMap<String, String>,
    revoked: HashMap<String, String>,
    retired: HashMap<String, String>,
    leases: HashMap<String, Lease>,
}

impl RouteTable {
    fn lease_blocks(&self, hash: &str, claimant: &str, now: Instant) -> bool {
        self.leases
            .get(hash)
            .is_some_and(|lease| lease.owner != claimant && lease.expires > now)
    }

    fn record_lease(&mut self, hash: String, owner: &str, ttl: Duration, now: Instant) {
        if ttl.is_zero() {
            return;
        }
        if !self.leases.contains_key(&hash) && self.leases.len() >= MAX_LEASES {
            self.leases.retain(|_, lease| lease.expires > now);
            if self.leases.len() >= MAX_LEASES {
                if let Some(oldest) = self
                    .leases
                    .iter()
                    .min_by_key(|(_, lease)| lease.expires)
                    .map(|(k, _)| k.clone())
                {
                    self.leases.remove(&oldest);
                }
            }
        }
        self.leases.insert(
            hash,
            Lease {
                owner: owner.to_owned(),
                expires: now + ttl,
            },
        );
    }

    /// Replaces `owner`'s retired machine tokens without letting one machine claim or
    /// poison another machine's active token, active route, or unexpired route lease.
    pub(super) fn set_retired(
        &mut self,
        owner: &str,
        retired: Vec<String>,
        online_agents: &HashSet<String>,
        now: Instant,
    ) {
        self.retired.retain(|_, o| o != owner);
        for h in retired
            .into_iter()
            .filter(|h| wire::is_token_hash(h) && h != owner)
            .take(wire::MAX_RETIRED)
        {
            if online_agents.contains(&h)
                || self.routes.get(&h).is_some_and(|o| o != owner)
                || self.lease_blocks(&h, owner, now)
            {
                continue;
            }
            self.retired.entry(h).or_insert_with(|| owner.to_owned());
        }
    }

    /// Replaces `owner`'s active routes and revoked routes atomically while enforcing
    /// lease ownership so another machine cannot hijack or permanently revoke (`4401`)
    /// routes belonging to a live or sleeping machine.
    pub(super) fn set_routes(
        &mut self,
        owner: &str,
        routes: Vec<String>,
        revoked: Vec<String>,
        lease_ttl: Duration,
        now: Instant,
    ) {
        self.routes.retain(|_, o| o != owner);
        self.revoked.retain(|_, o| o != owner);

        for h in routes
            .into_iter()
            .filter(|h| wire::is_token_hash(h) && h != owner)
            .take(wire::MAX_ROUTES)
        {
            if self.routes.contains_key(&h) || self.lease_blocks(&h, owner, now) {
                continue;
            }
            // If `owner` had previously revoked this route or re-claims an expired slot,
            // clear any stale revocation on it.
            if self.revoked.get(&h).is_some_and(|o| o == owner) {
                self.revoked.remove(&h);
            }
            self.routes.insert(h.clone(), owner.to_owned());
            self.record_lease(h, owner, lease_ttl, now);
        }

        for h in revoked
            .into_iter()
            .filter(|h| wire::is_token_hash(h) && h != owner)
            .take(wire::MAX_ROUTES)
        {
            if self.routes.contains_key(&h)
                || self.revoked.contains_key(&h)
                || self.lease_blocks(&h, owner, now)
            {
                continue;
            }
            self.revoked.insert(h.clone(), owner.to_owned());
            self.record_lease(h, owner, lease_ttl, now);
        }
    }

    /// Clears `owner`'s live v3 route and revocation entries (e.g., when a protocol < 3
    /// replacement registers for the same agent token).
    pub(super) fn clear_routes_only(&mut self, owner: &str) {
        self.routes.retain(|_, o| o != owner);
        self.revoked.retain(|_, o| o != owner);
    }

    /// Clears `owner`'s live route, revocation, and retired entries on disconnect while
    /// retaining its route leases until TTL expiry.
    pub(super) fn clear_agent(&mut self, owner: &str) {
        self.routes.retain(|_, o| o != owner);
        self.revoked.retain(|_, o| o != owner);
        self.retired.retain(|_, o| o != owner);
    }

    pub(super) fn lookup(&self, hash: &str) -> RouteHit {
        if let Some(owner) = self.routes.get(hash) {
            RouteHit::Active(owner.clone())
        } else if self.revoked.contains_key(hash) {
            RouteHit::Revoked
        } else if self.retired.contains_key(hash) {
            RouteHit::Retired
        } else {
            RouteHit::None
        }
    }
}
