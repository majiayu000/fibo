//! The sidebar, board, title chip and ⌘J share an owner for each host workspace.
use super::{Status, Workbench, listed_card};
use crate::machines::{Link, Remote, View};
use rustc_hash::FxHashMap;

impl View {
    /// The same queue for the machine, its spaces and ⌘J. Board history already
    /// excludes every session on a live terminal, including an attached background job.
    pub(in crate::workbench) fn waiting(
        &self,
    ) -> impl Iterator<Item = (Option<&str>, Option<Status>)> {
        let live = self
            .terminals
            .iter()
            .filter(|c| c.needs_you && listed_card(c))
            .map(|c| {
                (
                    Some(c.space.as_str()),
                    c.status.as_deref().and_then(Status::from_key),
                )
            });
        let history = self
            .board_history
            .iter()
            .filter(|s| s.needs_you)
            .map(|s| (s.space.as_deref(), Some(s.status)));
        live.chain(history)
    }

    pub(in crate::workbench) fn waiting_by_space(&self) -> FxHashMap<&str, usize> {
        let mut counts = FxHashMap::default();
        if self.link == Link::Online && !self.spec.quiet {
            for space in self.waiting().filter_map(|(space, _)| space) {
                *counts.entry(space).or_default() += 1;
            }
        }
        counts
    }
}

#[derive(Default)]
pub(in crate::workbench) struct RemoteWaiting {
    pub(super) routes: Vec<usize>,
    /// Maps each alias to the route whose rows are drawn in combined lists.
    owners: Vec<usize>,
    pub(super) wants: (usize, bool, bool),
}

impl RemoteWaiting {
    pub(in crate::workbench) fn owner_for(&self, route: usize) -> usize {
        self.owners.get(route).copied().unwrap_or(route)
    }

    fn from_machines(machines: &[Remote]) -> Self {
        // Prefer a live connection, then the newest revision. After a disconnect
        // keep one faded copy, never a disconnected entry in the attention queue.
        let mut instances = FxHashMap::default();
        for (route, machine) in machines.iter().enumerate() {
            let view = crate::sync::lock(&machine.view);
            let Some((instance, revision)) = &view.snapshot else {
                continue;
            };
            if !view.spec.quiet {
                let rank = (view.link == Link::Online, *revision);
                let best = instances.entry(instance.clone()).or_insert((rank, route));
                if rank > best.0 {
                    *best = (rank, route);
                }
            }
        }

        let mut routes = Vec::new();
        let mut owners = Vec::with_capacity(machines.len());
        for (route, machine) in machines.iter().enumerate() {
            let view = crate::sync::lock(&machine.view);
            let owner = view.snapshot.as_ref().and_then(|(id, _)| instances.get(id));
            owners.push(owner.map_or(route, |&(_, index)| index));
            // Keep the first online alias's position even when a later one is newer.
            if !view.spec.quiet
                && view.link == Link::Online
                && let Some(&(_, index)) = owner
                && !routes.contains(&index)
            {
                routes.push(index);
            }
        }

        let (mut count, mut asks, mut failed) = (0, false, false);
        for &route in &routes {
            let view = crate::sync::lock(&machines[route].view);
            for (_, status) in view.waiting() {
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
            owners,
            wants: (count, asks, failed),
        }
    }
}

impl Workbench {
    pub(in crate::workbench) fn listed_machine(&self, route: usize) -> bool {
        self.hosts.remote_waiting.owner_for(route) == route && !self.machine_quiet(route)
    }

    /// A scoped list uses the connection picked there. Combined lists use its owner.
    pub(in crate::workbench) fn front_listed_route(&self) -> Option<usize> {
        let route = self.front_remote_route()?;
        if self.machine_scope() == Some(route) || self.machine_quiet(route) {
            Some(route)
        } else {
            Some(self.hosts.remote_waiting.owner_for(route))
        }
    }

    pub(in crate::workbench) fn refresh_remote_waiting(&mut self) {
        self.hosts.remote_waiting = RemoteWaiting::from_machines(&self.machines);
        self.hosts.notices.retain(|instance, _| {
            self.hosts.remote_waiting.routes.iter().any(|&route| {
                let view = crate::sync::lock(&self.machines[route].view);
                view.snapshot.as_ref().is_some_and(|(id, _)| id == instance)
            })
        });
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
        assert_eq!(waiting.owner_for(0), 2);
        assert_eq!(waiting.owner_for(1), 1);
        assert_eq!(
            super::super::next_index(waiting.routes.len(), Some(0)),
            1,
            "⌘J reaches the different host next"
        );

        machines[2].view.lock().unwrap().spec.quiet = true;
        let waiting = RemoteWaiting::from_machines(&machines);
        assert_eq!(waiting.wants, (2, true, true));
        assert_eq!(waiting.routes, [0, 1], "attended alias takes over");
        assert_eq!(waiting.owner_for(2), 0);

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
    fn combined_lists_keep_one_faded_copy_and_follow_a_reconnected_alias() {
        let machines = [
            route("primary", Some(("one", 6)), Status::Review),
            route("other-host", Some(("two", 6)), Status::Review),
            route("alias", Some(("one", 7)), Status::Review),
        ];
        for machine in &machines {
            machine.view.lock().unwrap().link = Link::Offline("dropped".into());
        }
        let waiting = RemoteWaiting::from_machines(&machines);
        assert!(waiting.routes.is_empty());
        assert_eq!(waiting.owners, [2, 1, 2]);
        machines[0].view.lock().unwrap().link = Link::Online;
        let waiting = RemoteWaiting::from_machines(&machines);
        assert_eq!(waiting.routes, [0]);
        assert_eq!(waiting.owners, [0, 1, 0]);
        machines[2].view.lock().unwrap().link = Link::Online;
        let waiting = RemoteWaiting::from_machines(&machines);
        assert_eq!(waiting.routes, [2]);
        assert_eq!(waiting.owners, [2, 1, 2]);
    }

    #[test]
    fn a_recorded_session_counts_once_on_the_attended_alias() {
        let machines = [
            route("ssh", Some(("same", 1)), Status::Waiting),
            route("relay", Some(("same", 2)), Status::Review),
        ];
        let history = crate::machines::BoardSession {
            version: None,
            id: "exited-session".into(),
            space: Some("history-space".into()),
            cwd: "/project".into(),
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
    fn background_work_counts_once_in_its_space_before_and_after_attach() {
        use crate::workbench::board::remote::board_history;
        use fibo_core::content::{Content, Turn};
        use fibo_core::model::{BackgroundJob, Outcome, Space};

        let mut w = crate::workbench::tests::fixture();
        w.spaces.push(Space {
            id: "agent".into(),
            name: "Agent".into(),
            cwd: "/tmp/agent".into(),
        });
        let now = 90 * 86_400;
        let s = &mut w.agent_sessions[0];
        s.terminal = None;
        s.cwd = "/tmp/agent".into();
        s.outcome = Outcome::Open;
        w.background_jobs.push(BackgroundJob {
            runtime: s.runtime,
            cli_session_id: s.cli_session_id.clone(),
            id: "job".into(),
        });
        w.content.insert(
            s.id.clone(),
            Content {
                interactive: true,
                turn: Turn::Completed,
                updated: now,
                ..Default::default()
            }
            .into(),
        );
        let machine = route("far", Some(("host", 1)), Status::Review);
        let mut view = machine.view.lock().unwrap();
        for attached in [false, true] {
            if attached {
                w.terminals[0].space = "agent".into();
                w.agent_sessions[0].current = true;
                w.agent_sessions[0].terminal = Some("t0".into());
            }
            view.terminals = fibo_core::remote_cards::cards(&w, &Default::default(), now);
            view.board_history = board_history(&w, &view.terminals, now).into();
            assert_eq!(view.board_history.len(), usize::from(!attached));
            assert_eq!(view.waiting().count(), 1);
            assert_eq!(view.waiting_by_space()["agent"], 1);
        }
        view.link = Link::Offline("offline".into());
        assert!(view.waiting_by_space().is_empty());
    }

    #[test]
    fn the_reopened_route_waits_for_its_workspace_before_rejoining_navigation() {
        use crate::connection::StatusLink;
        use crate::host::store::Store;
        use crate::workbench::hosts::embedded_link;
        use fibo_core::protocol::RecognitionStatus;

        let machines = [
            route("reconnecting", Some(("host-a", 7)), Status::Waiting),
            route("stays-online", Some(("host-b", 3)), Status::Review),
        ];
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        let mut store = Store::new("/nonexistent/reconnect-fixture.sock".into(), tx);
        let status = |revision| StatusLink::Status {
            instance: "host-a".into(),
            status: Box::new(RecognitionStatus {
                workspace_revision: revision,
                ..RecognitionStatus::default()
            }),
        };
        let publish = |store: &Store| {
            machines[0].view.lock().unwrap().link = embedded_link(store);
            RemoteWaiting::from_machines(&machines).routes
        };

        store.take_link(status(7), 7);
        assert!(store.accept_workspace(Some("host-a"), 7, 7));
        assert_eq!(publish(&store), [0, 1]);
        store.take_link(StatusLink::Lost("SSH stream closed".into()), 7);
        store.take_link(status(8), 7);
        assert!(store.follow(8, 7), "status must ask for a newer workspace");
        assert_eq!(
            publish(&store),
            [1],
            "status landed before the delta. B stays in ⌘J, and old A stays out"
        );

        store.take_link(status(9), 7);
        assert!(store.accept_workspace(Some("host-a"), 8, 7));
        machines[0].view.lock().unwrap().snapshot = Some(("host-a".into(), 8));
        assert_eq!(
            publish(&store),
            [1],
            "an intermediate reply cannot restore A"
        );

        assert!(store.accept_workspace(Some("host-a"), 9, 8));
        {
            let mut a = machines[0].view.lock().unwrap();
            a.snapshot = Some(("host-a".into(), 9));
            a.terminals.clear();
        }
        assert_eq!(publish(&store), [0, 1]);
        assert_eq!(
            RemoteWaiting::from_machines(&machines).wants,
            (1, false, false)
        );

        store.take_link(StatusLink::Lost("SSH stream briefly closed".into()), 9);
        store.take_link(status(9), 9);
        assert_eq!(
            publish(&store),
            [0, 1],
            "the held revision is already current"
        );
        store.take_link(status(10), 9);
        assert_eq!(
            publish(&store),
            [0, 1],
            "steady-state updates do not mimic outages"
        );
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
