//! Per-agent route ownership, lease retention across sleep/reconnects, targeted route
//! waiters, and cross-agent isolation for `routes`, `revoked`, and `retired` token hashes.
use fibo_remote::wire;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

/// Default TTL a sleeping machine's route ownership stays protected against hijacking
/// or cross-agent `4401 UNPAIRED` revocation.
pub const DEFAULT_ROUTE_LEASE_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
/// Upper bound on retained route leases globally so churn cannot grow memory unboundedly.
const MAX_LEASES: usize = 65_536;
/// Upper bound on retained route leases per owning agent (`MAX_ROUTES` active + `MAX_ROUTES`
/// revoked) so one agent churning routes only evicts its own oldest leases, never another
/// sleeping machine's 7-day lease.
const MAX_LEASES_PER_OWNER: usize = wire::MAX_ROUTES * 2;
/// Upper bound on concurrent HTTP upgrades waiting up to `ROUTE_WAIT` for a route to appear.
const MAX_ROUTE_WAITERS: usize = 1024;
/// Upper bound on concurrent waiters for a single route hash.
const MAX_WAITERS_PER_ROUTE: usize = 16;

type LeaseKey = (Instant, u64, Arc<str>);
type WaiterList = Vec<(u64, oneshot::Sender<()>)>;

#[derive(Debug, Clone)]
struct Lease {
    owner: Arc<str>,
    expires: Instant,
    seq: u64,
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

pub(super) struct RouteTable {
    routes: HashMap<String, String>,
    revoked: HashMap<String, String>,
    retired: HashMap<String, String>,
    leases: HashMap<Arc<str>, Lease>,
    /// Global expiry index `(expires, seq, route_hash)` for O(log N) expiry pruning/eviction.
    lease_order: BTreeSet<LeaseKey>,
    /// Per-owner expiry index so one agent hitting its cap evicts only its own oldest lease.
    owner_leases: HashMap<Arc<str>, BTreeSet<LeaseKey>>,
    next_seq: u64,
    max_leases: usize,
    max_leases_per_owner: usize,
    /// Targeted waiters keyed by route hash waiting for that specific hash to be published.
    waiters: HashMap<String, WaiterList>,
    waiter_count: usize,
    next_waiter_id: u64,
}

impl Default for RouteTable {
    fn default() -> Self {
        Self::with_caps(MAX_LEASES, MAX_LEASES_PER_OWNER)
    }
}

impl RouteTable {
    fn with_caps(max_leases: usize, max_leases_per_owner: usize) -> Self {
        Self {
            routes: HashMap::new(),
            revoked: HashMap::new(),
            retired: HashMap::new(),
            leases: HashMap::new(),
            lease_order: BTreeSet::new(),
            owner_leases: HashMap::new(),
            next_seq: 0,
            max_leases,
            max_leases_per_owner,
            waiters: HashMap::new(),
            waiter_count: 0,
            next_waiter_id: 0,
        }
    }

    fn lease_blocks(&self, hash: &str, claimant: &str, now: Instant) -> bool {
        self.leases
            .get(hash)
            .is_some_and(|lease| lease.owner.as_ref() != claimant && lease.expires > now)
    }

    fn remove_lease_entry(&mut self, hash: &str) {
        if let Some((hash_arc, old)) = self.leases.remove_entry(hash) {
            let key = (old.expires, old.seq, hash_arc);
            self.lease_order.remove(&key);
            if let Some(set) = self.owner_leases.get_mut(old.owner.as_ref()) {
                set.remove(&key);
                if set.is_empty() {
                    self.owner_leases.remove(old.owner.as_ref());
                }
            }
        }
    }

    fn prune_expired_for_owner(&mut self, owner: &str, now: Instant) {
        loop {
            let expired = self
                .owner_leases
                .get(owner)
                .and_then(|set| set.first())
                .filter(|(exp, _, _)| *exp <= now)
                .cloned();
            let Some(key) = expired else { break };
            self.remove_lease_entry(&key.2);
        }
    }

    fn evict_oldest_for_owner(&mut self, owner: &str) -> bool {
        let Some(key) = self
            .owner_leases
            .get(owner)
            .and_then(|set| set.first())
            .cloned()
        else {
            return false;
        };
        self.remove_lease_entry(&key.2);
        true
    }

    fn prune_expired_global(&mut self, now: Instant) {
        while let Some(key) = self
            .lease_order
            .first()
            .filter(|(exp, _, _)| *exp <= now)
            .cloned()
        {
            self.remove_lease_entry(&key.2);
        }
    }

    fn evict_oldest_global(&mut self) -> bool {
        let Some(key) = self.lease_order.first().cloned() else {
            return false;
        };
        self.remove_lease_entry(&key.2);
        true
    }

    fn record_lease(&mut self, hash: String, owner: &str, ttl: Duration, now: Instant) {
        if ttl.is_zero() || self.max_leases == 0 || self.max_leases_per_owner == 0 {
            return;
        }
        let Some(expires) = now.checked_add(ttl) else {
            return;
        };
        self.remove_lease_entry(&hash);

        // Enforce per-owner cap before global cap so one churning agent only evicts its own
        // oldest leases and cannot displace another sleeping machine's 7-day leases.
        if self
            .owner_leases
            .get(owner)
            .is_some_and(|set| set.len() >= self.max_leases_per_owner)
        {
            self.prune_expired_for_owner(owner, now);
            while self
                .owner_leases
                .get(owner)
                .is_some_and(|set| set.len() >= self.max_leases_per_owner)
            {
                if !self.evict_oldest_for_owner(owner) {
                    break;
                }
            }
        }

        // Enforce global cap in O(log N) without scanning unexpired leases.
        if self.leases.len() >= self.max_leases {
            self.prune_expired_global(now);
            while self.leases.len() >= self.max_leases {
                if !self.evict_oldest_global() {
                    break;
                }
            }
        }

        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        let hash_arc: Arc<str> = Arc::from(hash);
        let owner_arc: Arc<str> = self
            .owner_leases
            .get_key_value(owner)
            .map(|(k, _)| Arc::clone(k))
            .unwrap_or_else(|| Arc::from(owner));
        let key = (expires, seq, Arc::clone(&hash_arc));
        self.leases.insert(
            hash_arc,
            Lease {
                owner: Arc::clone(&owner_arc),
                expires,
                seq,
            },
        );
        self.lease_order.insert(key.clone());
        self.owner_leases.entry(owner_arc).or_default().insert(key);
    }

    fn take_waiters(&mut self, hash: &str, out: &mut Vec<oneshot::Sender<()>>) {
        if let Some(list) = self.waiters.remove(hash) {
            self.waiter_count = self.waiter_count.saturating_sub(list.len());
            out.extend(list.into_iter().map(|(_, tx)| tx));
        }
    }

    pub(super) fn wake_hash(&mut self, hash: &str) -> Vec<oneshot::Sender<()>> {
        let mut out = Vec::new();
        self.take_waiters(hash, &mut out);
        out
    }

    pub(super) fn register_waiter(&mut self, hash: String) -> Option<(u64, oneshot::Receiver<()>)> {
        if self.waiter_count >= MAX_ROUTE_WAITERS {
            return None;
        }
        if self
            .waiters
            .get(&hash)
            .is_some_and(|list| list.len() >= MAX_WAITERS_PER_ROUTE)
        {
            return None;
        }
        let id = self.next_waiter_id;
        self.next_waiter_id = self.next_waiter_id.wrapping_add(1);
        let (tx, rx) = oneshot::channel();
        self.waiters.entry(hash).or_default().push((id, tx));
        self.waiter_count += 1;
        Some((id, rx))
    }

    pub(super) fn cancel_waiter(&mut self, hash: &str, id: u64) {
        let remove_key = if let Some(list) = self.waiters.get_mut(hash) {
            if let Some(pos) = list.iter().position(|(wid, _)| *wid == id) {
                list.swap_remove(pos);
                self.waiter_count = self.waiter_count.saturating_sub(1);
            }
            list.is_empty()
        } else {
            false
        };
        if remove_key {
            self.waiters.remove(hash);
        }
    }

    /// Replaces `owner`'s retired machine tokens without letting one machine claim or
    /// poison another machine's active token, active route, or unexpired route lease.
    pub(super) fn set_retired(
        &mut self,
        owner: &str,
        retired: Vec<String>,
        is_online: impl Fn(&str) -> bool,
        now: Instant,
    ) -> Vec<oneshot::Sender<()>> {
        self.retired.retain(|_, o| o != owner);
        let mut woken = Vec::new();
        for h in retired
            .into_iter()
            .filter(|h| wire::is_token_hash(h) && h != owner)
            .take(wire::MAX_RETIRED)
        {
            if is_online(&h)
                || self.routes.get(&h).is_some_and(|o| o != owner)
                || self.lease_blocks(&h, owner, now)
            {
                continue;
            }
            if !self.retired.contains_key(&h) {
                self.take_waiters(&h, &mut woken);
                self.retired.insert(h, owner.to_owned());
            }
        }
        woken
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
    ) -> Vec<oneshot::Sender<()>> {
        self.routes.retain(|_, o| o != owner);
        self.revoked.retain(|_, o| o != owner);
        let mut woken = Vec::new();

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
            self.take_waiters(&h, &mut woken);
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
            self.take_waiters(&h, &mut woken);
            self.revoked.insert(h.clone(), owner.to_owned());
            self.record_lease(h, owner, lease_ttl, now);
        }
        woken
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

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(n: usize) -> String {
        format!("{n:064x}")
    }

    #[test]
    fn single_agent_churn_cannot_evict_another_sleeping_machines_lease() {
        let mut table = RouteTable::with_caps(32, 8);
        let ttl = DEFAULT_ROUTE_LEASE_TTL;
        let t0 = Instant::now();
        let victim = hash(1);
        let victim_route = hash(2);
        let attacker = hash(3);

        table.set_routes(&victim, vec![victim_route.clone()], vec![], ttl, t0);
        table.clear_agent(&victim);

        // Attacker floods far more distinct routes than the global lease table capacity.
        for batch in 0..10 {
            let batch_routes: Vec<String> = (0..16).map(|i| hash(100 + batch * 16 + i)).collect();
            table.set_routes(
                &attacker,
                batch_routes,
                vec![],
                ttl,
                t0 + Duration::from_millis(batch as u64 + 1),
            );
        }

        assert!(
            table.owner_leases.get(attacker.as_str()).unwrap().len() <= 8,
            "per-owner lease cap must bound a single agent"
        );
        assert!(
            table.leases.contains_key(victim_route.as_str()),
            "victim's 7-day lease must survive single-agent route spam"
        );
        assert_eq!(table.leases.len(), table.lease_order.len());
        let sum: usize = table.owner_leases.values().map(BTreeSet::len).sum();
        assert_eq!(sum, table.leases.len());

        // Attacker still cannot hijack or revoke victim_route.
        table.set_routes(
            &attacker,
            vec![victim_route.clone()],
            vec![],
            ttl,
            t0 + Duration::from_secs(60),
        );
        assert_eq!(table.lookup(&victim_route), RouteHit::None);
        table.set_routes(
            &attacker,
            vec![],
            vec![victim_route.clone()],
            ttl,
            t0 + Duration::from_secs(61),
        );
        assert_eq!(table.lookup(&victim_route), RouteHit::None);
    }

    #[test]
    fn global_cap_prunes_expired_first_and_keeps_indices_consistent() {
        let mut table = RouteTable::with_caps(4, 2);
        let t0 = Instant::now();
        let short = Duration::from_secs(10);
        let long = Duration::from_secs(1000);

        table.set_routes(&hash(1), vec![hash(101)], vec![], short, t0);
        table.set_routes(
            &hash(2),
            vec![hash(102)],
            vec![],
            long,
            t0 + Duration::from_secs(1),
        );
        table.set_routes(
            &hash(3),
            vec![hash(103)],
            vec![],
            long,
            t0 + Duration::from_secs(2),
        );
        table.set_routes(
            &hash(4),
            vec![hash(104)],
            vec![],
            long,
            t0 + Duration::from_secs(3),
        );
        assert_eq!(table.leases.len(), 4);

        // After short TTL expires, a new owner reuses that slot without evicting unexpired leases.
        table.set_routes(
            &hash(5),
            vec![hash(105)],
            vec![],
            long,
            t0 + Duration::from_secs(20),
        );
        assert!(!table.leases.contains_key(hash(101).as_str()));
        for id in [102, 103, 104, 105] {
            assert!(table.leases.contains_key(hash(id).as_str()));
        }

        // With all 4 leases unexpired, a 6th distinct owner evicts the oldest unexpired (102).
        table.set_routes(
            &hash(6),
            vec![hash(106)],
            vec![],
            long,
            t0 + Duration::from_secs(21),
        );
        assert!(!table.leases.contains_key(hash(102).as_str()));
        assert!(table.leases.contains_key(hash(106).as_str()));
        assert_eq!(table.leases.len(), 4);
        assert_eq!(table.lease_order.len(), 4);
        let sum: usize = table.owner_leases.values().map(BTreeSet::len).sum();
        assert_eq!(sum, 4);
    }

    #[test]
    fn targeted_waiters_wake_only_matching_hash_and_cancel_cleanly() {
        let mut table = RouteTable::default();
        let wanted = hash(10);
        let unrelated = hash(20);
        let (id_unrel, mut rx_unrel) = table.register_waiter(unrelated.clone()).unwrap();
        let (_id_want, mut rx_want) = table.register_waiter(wanted.clone()).unwrap();
        assert_eq!(table.waiter_count, 2);

        let woken = table.set_routes(
            &hash(1),
            vec![wanted.clone()],
            vec![],
            DEFAULT_ROUTE_LEASE_TTL,
            Instant::now(),
        );
        for tx in woken {
            let _ = tx.send(());
        }
        assert!(rx_want.try_recv().is_ok(), "matching waiter must be woken");
        assert!(
            matches!(
                rx_unrel.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            ),
            "unrelated waiter must stay asleep"
        );
        assert_eq!(table.waiter_count, 1);

        table.cancel_waiter(&unrelated, id_unrel);
        assert_eq!(table.waiter_count, 0);
        assert!(table.waiters.is_empty());
    }
}
