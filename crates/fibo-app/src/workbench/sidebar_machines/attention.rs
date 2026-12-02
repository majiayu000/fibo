//! The title chip and ⌘J use the same attended connection for each host workspace.
use super::{Status, Workbench, listed_card};
use crate::machines::{Link, Remote};
use rustc_hash::FxHashMap;
use std::collections::hash_map::Entry;

#[derive(Default)]
pub(in crate::workbench) struct RemoteWaiting {
    pub(super) routes: Vec<usize>,
    pub(super) wants: (usize, bool, bool),
}

impl RemoteWaiting {
    /// Translate the alias already in front to the route used by the queue.
    pub(super) fn owner_for(&self, machines: &[Remote], route: usize) -> Option<usize> {
        if self.routes.contains(&route) {
            return Some(route);
        }
        let view = machines.get(route)?.view.lock().unwrap();
        let (instance, _) = view.snapshot.as_ref()?;
        self.routes.iter().copied().find(|&owner| {
            machines[owner]
                .view
                .lock()
                .unwrap()
                .snapshot
                .as_ref()
                .is_some_and(|(id, _)| id == instance)
        })
    }

    fn from_machines(machines: &[Remote]) -> Self {
        let mut routes = Vec::new();
        let mut instances = FxHashMap::default();
        for (route, machine) in machines.iter().enumerate() {
            let view = machine.view.lock().unwrap();
            let Some((instance, revision)) = &view.snapshot else {
                continue;
            };
            if view.link != Link::Online || view.spec.quiet {
                continue;
            }
            match instances.entry(instance.clone()) {
                Entry::Vacant(entry) => {
                    entry.insert((*revision, routes.len()));
                    routes.push(route);
                }
                Entry::Occupied(mut entry) => {
                    let (previous, slot) = entry.get_mut();
                    if revision > previous {
                        *previous = *revision;
                        routes[*slot] = route;
                    }
                }
            }
        }

        let (mut count, mut asks, mut failed) = (0, false, false);
        for &route in &routes {
            let view = machines[route].view.lock().unwrap();
            let live = view
                .terminals
                .iter()
                .filter(|c| c.needs_you && listed_card(c))
                .map(|c| c.status.as_deref().and_then(Status::from_key));
            let history = view
                .board_history
                .iter()
                .filter(|s| s.needs_you)
                .map(|s| Some(s.status));
            for status in live.chain(history) {
                count += 1;
                match status {
                    Some(Status::Waiting) => asks = true,
                    Some(Status::Error) => failed = true,
                    _ => {}
                }
            }
        }
        Self {
            routes,
            wants: (count, asks, failed),
        }
    }
}

impl Workbench {
    pub(in crate::workbench) fn refresh_remote_waiting(&mut self) {
        self.hosts.remote_waiting = RemoteWaiting::from_machines(&self.machines);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machines::Spec;
    use fibo_remote::protocol::Card;

    fn route(host: &str, snapshot: Option<(&str, u64)>, status: Status) -> Remote {
        let remote = Remote::new(Spec::new(host.into()));
        let card: Card = serde_json::from_value(serde_json::json!({
            "id":"shared-terminal", "space":"shared-space", "tab":"shared-tab",
            "cwd":"/", "phase":"idle", "agent":null, "session":"shared-session",
            "title":"same title", "approval":null, "waiting":null,
            "status":status.key(), "needs_you":true,
        }))
        .unwrap();
        {
            let mut v = remote.view.lock().unwrap();
            v.link = Link::Online;
            v.snapshot = snapshot.map(|(instance, revision)| (instance.to_owned(), revision));
            v.terminals.push(card);
        }
        remote
    }

    #[test]
    fn attention_counts_each_current_host_once_and_keeps_other_hosts() {
        let machines = [
            route("via-ssh", Some(("host-one", 7)), Status::Waiting),
            route("different-machine", Some(("host-two", 7)), Status::Error),
            route("via-relay", Some(("host-one", 8)), Status::Review),
        ];
        let waiting = RemoteWaiting::from_machines(&machines);
        assert_eq!(waiting.wants, (2, false, true));
        assert_eq!(waiting.routes, [2, 1], "newer alias in the same queue slot");
        assert_eq!(waiting.owner_for(&machines, 0), Some(2));
        assert_eq!(waiting.owner_for(&machines, 1), Some(1));
        assert_eq!(
            super::super::next_index(waiting.routes.len(), Some(0)),
            1,
            "⌘J reaches the different host next"
        );

        machines[2].view.lock().unwrap().spec.quiet = true;
        let waiting = RemoteWaiting::from_machines(&machines);
        assert_eq!(waiting.wants, (2, true, true));
        assert_eq!(waiting.routes, [0, 1], "attended alias takes over");
        assert_eq!(waiting.owner_for(&machines, 2), Some(0));

        let mut ssh = machines[0].view.lock().unwrap();
        ssh.link = Link::Offline("disconnected".into());
        drop(ssh);
        let waiting = RemoteWaiting::from_machines(&machines);
        assert_eq!(waiting.wants, (1, false, true));
        assert_eq!(waiting.routes, [1], "quiet and offline are skipped");

        machines[2].view.lock().unwrap().spec.quiet = false;
        let waiting = RemoteWaiting::from_machines(&machines);
        assert_eq!(waiting.wants, (2, false, true));
        assert_eq!(waiting.routes, [1, 2], "a healthy alias takes over");

        machines[0].view.lock().unwrap().snapshot = Some(("host-three".into(), 1));
        machines[0].view.lock().unwrap().link = Link::Online;
        let waiting = RemoteWaiting::from_machines(&machines);
        assert_eq!(waiting.wants, (3, true, true));
        assert_eq!(
            waiting.routes,
            [0, 1, 2],
            "the alias reached a different host"
        );
    }

    #[test]
    fn a_recorded_session_counts_once_on_the_attended_alias() {
        let machines = [
            route("ssh", Some(("same", 1)), Status::Waiting),
            route("relay", Some(("same", 2)), Status::Review),
        ];
        let history = crate::machines::BoardSession {
            id: "exited-session".into(),
            title: "needs a decision".into(),
            agent: fibo_core::agent::Agent::Codex,
            status: Status::Error,
            column: fibo_core::status_group::Column::Needs,
            at: 1,
            needs_you: true,
            seen: fibo_core::model::SeenSession {
                outcome: fibo_core::model::Outcome::Open,
                turn: "one".into(),
            },
        };
        for machine in &machines {
            machine.view.lock().unwrap().board_history = vec![history.clone()].into();
        }
        let waiting = RemoteWaiting::from_machines(&machines);
        assert_eq!(waiting.routes, [1]);
        assert_eq!(waiting.wants, (2, false, true));
    }

    #[test]
    fn a_reconnection_without_its_workspace_cannot_claim_an_alias_slot() {
        let machines = [
            route("link-up", None, Status::Waiting),
            route("already-synchronized", Some(("host", 4)), Status::Review),
        ];
        let waiting = RemoteWaiting::from_machines(&machines);
        assert_eq!(waiting.wants, (1, false, false));
        assert_eq!(waiting.routes, [1]);
    }
}
