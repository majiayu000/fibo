//! A CLI's approvals through its own API (`Adapter::answers`), when it has one and this
//! process opened a port. The screen still says that it waits; the API says what about, and
//! takes the answer without guessing at a cursor. Without a port: the screen alone.
use super::*;
use crate::cli_http::{self, Asked};
use fibo_core::agent_answers::Answers;
use fibo_core::content::Content;

mod notification;
pub(super) mod phone;
pub(super) use notification::{allow_notification, notification};

/// A process found just after a restart may not be tied to its session yet.
const PID_TRIES: u32 = 5;

/// Shared by approval cards, desktop notices and phone pushes. A timeout
/// after POST does not prove failure, so it never restores the offer.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Delivery {
    Offered,
    Used,
    Answered,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct ScopedAsk {
    target: ControlTarget,
    sessions: Vec<String>,
    ask: Asked,
    run: String,
    endpoint: cli_http::Endpoint,
    pub(super) instance: uuid::Uuid,
    delivery: Delivery,
    notification: Option<notification::Action>,
}

impl ScopedAsk {
    fn new(
        target: ControlTarget,
        sessions: Vec<String>,
        ask: Asked,
        run: String,
        endpoint: cli_http::Endpoint,
    ) -> Self {
        Self {
            target,
            sessions,
            ask,
            run,
            endpoint,
            instance: uuid::Uuid::new_v4(),
            delivery: Delivery::Offered,
            notification: None,
        }
    }

    pub(super) fn consumed(&self) -> bool {
        self.delivery != Delivery::Offered
    }
    fn take(&mut self) -> bool {
        if self.consumed() {
            return false;
        }
        self.delivery = Delivery::Used;
        true
    }

    // OpenCode can report a new request before it repaints. Delay the
    // screen update only when the visible prompt identifies the old one.
    // This comparison never authorizes an answer.
    fn still_shows_answered(&self, screen: &crate::screen_rules::Explained, next: &Self) -> bool {
        let Ok(hit) = &screen.found else { return false };
        let action = hit
            .question
            .strip_prefix("→ ")
            .and_then(|s| s.split_once(' '));
        let command = hit.question.strip_prefix("$ ");
        let subject = command
            .or_else(|| {
                hit.evidence
                    .iter()
                    .find_map(|line| line.strip_prefix("Path: "))
            })
            .or_else(|| action.map(|(_, subject)| subject));
        let Some(text) = subject.filter(|s| !s.is_empty()) else {
            return false;
        };
        // The question can be absolute while the prompt shows a relative path.
        // Compare the full provider label, including any parent directories.
        let names = |ask: &Asked| {
            text == ask.question || (command.is_none() && Some(text) == ask.menu_pattern.as_deref())
        };
        if !names(&self.ask) {
            return false;
        }
        if let Some((verb, _)) = action {
            let old = verb.eq_ignore_ascii_case(&self.ask.kind);
            if old != verb.eq_ignore_ascii_case(&next.ask.kind) {
                return old;
            }
        }
        !names(&next.ask)
    }

    fn same_provider_request(&self, other: &Self) -> bool {
        self.run == other.run
            && self.endpoint == other.endpoint
            && self.ask.id == other.ask.id
            && self.ask.session == other.ask.session
    }

    fn same_instance(&self, other: &Self) -> bool {
        self.target == other.target && self.same_provider_request(other)
    }

    fn same_request(&self, other: &Self) -> bool {
        self.same_instance(other) && self.sessions == other.sessions && self.ask == other.ask
    }
}

impl Host {
    pub(super) fn approval_target(&self, terminal: &str) -> Option<ControlTarget> {
        let s = self.workspace.current_agent(terminal)?;
        Some(ControlTarget {
            session: s.id.clone(),
            turn: self
                .workspace
                .current_turn(&s.id)
                .unwrap_or_default()
                .to_owned(),
        })
    }

    fn set_http_ask(&mut self, terminal: String, entry: ScopedAsk) {
        if let Some(wait) = self.waits.get_mut(&terminal) {
            wait.provider = Some(entry.instance);
        }
        self.http_asks.insert(terminal, entry);
    }

    fn ask_for_wait(&self, terminal: &str) -> Option<&ScopedAsk> {
        let instance = self.waits.get(terminal)?.provider?;
        self.http_asks
            .get(terminal)
            .filter(|entry| entry.instance == instance)
    }

    pub(super) fn shown_http_ask(&self, terminal: &str) -> Option<&ScopedAsk> {
        self.screen_waits
            .get(terminal)
            .filter(|seen| seen.blocks_chat_input())?;
        let entry = self.ask_for_wait(terminal)?;
        let owner = self.workspace.current_agent(terminal)?;
        (self.run_token(terminal) == Some(entry.run.as_str())
            && self.approval_target(terminal).as_ref() == Some(&entry.target)
            && self
                .approval_sessions(owner)
                .eq(entry.sessions.iter().map(String::as_str))
            && !entry.consumed())
        .then_some(entry)
    }

    pub(super) fn http_ask(&self, terminal: &str) -> Option<&Asked> {
        self.shown_http_ask(terminal).map(|entry| &entry.ask)
    }

    pub(super) fn http_approval(&self, terminal: &str) -> Option<fibo_remote::protocol::Ask> {
        let mut ask = visible(self.http_ask(terminal)?);
        ask.instance = self.wait_instance(terminal);
        Some(ask)
    }

    fn approval_sessions<'a>(&'a self, owner: &'a AgentSession) -> impl Iterator<Item = &'a str> {
        let children = self
            .workspace
            .content
            .get(&owner.id)
            .into_iter()
            .flat_map(|content| &content.subagents)
            .filter(|child| child.ended.is_none())
            .map(|child| child.id.as_str());
        std::iter::once(owner.cli_session_id.as_str())
            .chain(children)
            .filter(|id| !id.is_empty())
    }

    fn confirmed_pid(&self, terminal: &str, pid: u32) -> bool {
        self.bound_process(terminal).is_some_and(|(p, birth, _)| {
            p == pid && fibo_platform::inspect::started_micros(p) == Some(birth)
        })
    }

    fn answers_of(&self, terminal: &str) -> Option<(&'static Answers, Option<u32>, &AgentSession)> {
        let s = self.workspace.current_agent(terminal)?;
        let api = crate::agents::adapter(s.runtime).answers()?;
        let pid = self.bound_process(terminal).map(|(pid, _, _)| pid);
        Some((api, pid, s))
    }
    /// Reuse the busy screen sample to schedule the normal check on transitions.
    /// A blank can be a partial repaint. Only a settled blank ends the wait.
    pub(super) fn busy_permission_changed(&self, id: &str, tail: &str) -> bool {
        let Some(owner) = self.workspace.current_agent(id) else {
            return false;
        };
        if crate::agents::adapter(owner.runtime).answers().is_none() || tail.trim().is_empty() {
            return false;
        }
        let previous = self.screen_waits.get(id);
        let seen = crate::screen_rules::explain(crate::screen_rules::rules(owner.runtime), tail);
        if !seen.blocks_chat_input() {
            return previous.is_some_and(|old| old.blocks_chat_input());
        }
        // Only follow_notification can confirm a successor to an answered request.
        !self.http_asks.get(id).is_some_and(ScopedAsk::consumed)
            && (previous != Some(&seen) || !self.waits.contains_key(id))
    }

    /// A turn ID can arrive during or after the first GET. The old target is
    /// invalid either way, even if the permission menu never changes again.
    pub(super) fn permission_gained_turn(&self, id: &str, next: &Workspace) -> bool {
        self.screen_waits
            .get(id)
            .is_some_and(|s| s.blocks_chat_input())
            && !self.http_asks.get(id).is_some_and(ScopedAsk::consumed)
            && self.workspace.current_agent(id).is_some_and(|owner| {
                self.workspace.current_turn(&owner.id).is_none()
                    && next.current_turn(&owner.id).is_some()
                    && crate::agents::adapter(owner.runtime).answers().is_some()
            })
    }

    /// A quiet screen, read: asks the API while it shows a wait, forgets otherwise.
    pub(super) fn http_ask_read(
        &mut self,
        shared: &Shared,
        id: &str,
        waiting: bool,
    ) -> io::Result<()> {
        if self.answers_of(id).is_none() {
            return Ok(());
        }
        if waiting {
            Self::read_http_ask(shared, id, None);
        } else if !self.http_asks.get(id).is_some_and(ScopedAsk::consumed)
            && self.http_asks.remove(id).is_some()
        {
            self.bump_overlay_revision()?;
        }
        Ok(())
    }

    /// Some CLIs keep drawing a spinner behind successive approval dialogs. After
    /// we answered one, reuse the already sampled busy screen to look for the next
    /// one, but only publish it once that same CLI proves a different request ID.
    pub(super) fn follow_notification(
        &mut self,
        shared: &Shared,
        id: &str,
        tail: &str,
    ) -> Option<thread::JoinHandle<()>> {
        let entry = self
            .http_asks
            .get(id)
            .filter(|entry| entry.delivery == Delivery::Answered)?;
        if !entry
            .target
            .can_check_next_approval(&self.approval_target(id)?)
        {
            return None;
        }
        let (_, pid, agent) = self.answers_of(id)?;
        let pid = pid?;
        if entry.run != self.run_token(id)? {
            return None;
        }
        let endpoint = entry.endpoint.clone();
        let seen = crate::screen_rules::explain(crate::screen_rules::rules(agent.runtime), tail);
        seen.blocks_chat_input()
            .then(|| Self::read_http_ask(shared, id, Some((seen, pid, endpoint))))
    }

    fn read_http_ask(
        shared: &Shared,
        id: &str,
        followup: Option<(crate::screen_rules::Explained, u32, cli_http::Endpoint)>,
    ) -> thread::JoinHandle<()> {
        let started = Instant::now();
        let (weak, id) = (Arc::downgrade(shared), id.to_owned());
        thread::spawn(move || {
            for _ in 0..PID_TRIES {
                let Some(shared) = weak.upgrade() else { return };
                let (target, api, pid, sessions, previous_read, run) = {
                    let Ok(host) = lock(&shared) else { return };
                    let Some(target) = host.approval_target(&id) else {
                        return;
                    };
                    let Some((api, pid, owner)) = host.answers_of(&id) else {
                        return;
                    };
                    let sessions: Vec<_> =
                        host.approval_sessions(owner).map(str::to_owned).collect();
                    let previous = host.http_asks.get(&id).cloned();
                    (
                        target,
                        api,
                        pid,
                        sessions,
                        previous,
                        host.run_token(&id).map(str::to_owned),
                    )
                };
                if followup
                    .as_ref()
                    .is_some_and(|(_, original, _)| Some(*original) != pid)
                {
                    return;
                }
                let (Some(pid), Some(run)) = (pid, run) else {
                    drop(shared);
                    thread::sleep(Duration::from_secs(1));
                    continue;
                };
                let endpoint = match followup.as_ref() {
                    Some((_, _, expected)) => cli_http::notification_endpoint(api, pid)
                        .filter(|current| current == expected),
                    None => cli_http::endpoint(api, pid),
                };
                let asked = match endpoint
                    .as_ref()
                    .map(|at| cli_http::pending_approval(api, at, &sessions))
                {
                    Some(Ok(asked)) => asked,
                    // An unreachable API has not said the offered request is gone.
                    _ if previous_read
                        .as_ref()
                        .is_some_and(|a| a.notification.is_some()) =>
                    {
                        return
                    }
                    _ => None,
                };
                let Ok(mut host) = lock(&shared) else { return };
                if host.run_token(&id) != Some(&run)
                    || host
                        .waits
                        .get(&id)
                        .map_or(followup.is_none(), |w| w.changed > started)
                    || host.approval_target(&id).as_ref() != Some(&target)
                    || !host.answers_of(&id).is_some_and(|(_, p, owner)| {
                        p == Some(pid)
                            && host
                                .approval_sessions(owner)
                                .eq(sessions.iter().map(String::as_str))
                    })
                    || (followup.is_none()
                        && !host
                            .screen_waits
                            .get(&id)
                            .is_some_and(|seen| seen.blocks_chat_input()))
                    || host
                        .screen_answered
                        .get(&id)
                        .is_some_and(|answer| *answer >= started)
                {
                    return;
                }
                let previous = host.http_asks.get(&id);
                // A read started before the notification changed cannot erase the
                // newer pending request or the one-use handle already issued for it.
                if previous != previous_read.as_ref() {
                    return;
                }
                let receipt = previous.filter(|old| {
                    old.consumed() && old.target.can_check_next_approval(&target) && old.run == run
                });
                if followup.is_some()
                    && !receipt.is_some_and(|old| old.delivery == Delivery::Answered)
                {
                    return;
                }
                let changed = match asked {
                    Some(ask) => {
                        let Some(endpoint) = endpoint else { return };
                        let entry = ScopedAsk::new(target, sessions, ask, run, endpoint);
                        let attached = host.ask_for_wait(&id);
                        // A quiet redraw can detach the wait while the POST is in flight.
                        // Its receipt still identifies the answered menu on either read path.
                        let screen = followup
                            .as_ref()
                            .map(|(seen, ..)| seen)
                            .or_else(|| host.screen_waits.get(&id));
                        if let (Some(seen), Some(old)) = (screen, receipt) {
                            if old.endpoint == entry.endpoint
                                && old.still_shows_answered(seen, &entry)
                            {
                                return;
                            }
                        }
                        // Learning a turn can invalidate an offered button. It cannot
                        // make a POST to this same provider request available again.
                        if attached.is_some_and(|current| current.same_request(&entry))
                            || previous.is_some_and(|current| {
                                current.consumed() && current.same_provider_request(&entry)
                            })
                        {
                            false
                        } else {
                            // A new provider ID advances the wait only if the screen
                            // or log hasn't already announced the next question.
                            let replaces = attached
                                .is_some_and(|current| !current.same_provider_request(&entry));
                            if replaces || !host.waits.contains_key(&id) {
                                host.observe_wait(&id, true);
                            }
                            host.set_http_ask(id.clone(), entry);
                            true
                        }
                    }
                    None if previous.is_some_and(ScopedAsk::consumed) => false,
                    None => host.http_asks.remove(&id).is_some(),
                };
                if changed {
                    // Publish each new action with its own screen, even if a redraw
                    // already advanced the reminder. Don't advance it a second time.
                    let result = match followup {
                        Some((seen, ..)) => match host.screen_waits.get_mut(&id) {
                            Some(shown) if shown.waiting() => {
                                *shown = seen;
                                host.bump_overlay_revision()
                            }
                            _ => host.set_screen_wait(&id, Some(seen)),
                        },
                        None => host.bump_overlay_revision(),
                    };
                    if let Err(e) = result {
                        log::warn!("cli api: {e}");
                    }
                }
                return;
            }
        })
    }
    fn finish_http(&mut self, terminal: &str, instance: uuid::Uuid, started: Instant) {
        let Some(entry) = self.http_asks.get(terminal) else {
            return;
        };
        let Some(target) = self.approval_target(terminal) else {
            return;
        };
        if entry.instance != instance
            || !entry.target.can_check_next_approval(&target)
            || self.run_token(terminal) != Some(&entry.run)
        {
            return;
        }
        let same_display = entry.target == target;
        if let Some(entry) = self.http_asks.get_mut(terminal) {
            entry.delivery = Delivery::Answered;
        }
        if same_display {
            approval::finish_display(self, terminal, started);
        }
    }

    /// What the API said, over the card's approval.
    pub(super) fn overlay_http_ask(&self, terminal: &str, c: &mut Content) {
        if let Some(entry) = self.shown_http_ask(terminal) {
            let a = &entry.ask;
            c.approval = a.question.clone();
            c.approval_kind = a.kind.clone();
            c.approval_always = a.always.clone();
        }
    }
}
fn visible(a: &Asked) -> fibo_remote::protocol::Ask {
    fibo_remote::protocol::Ask {
        question: a.question.clone(),
        kind: a.kind.clone(),
        subject: a.question.clone(),
        always: (!a.always.is_empty()).then(|| a.always.clone()),
        ..Default::default()
    }
}

/// A missing endpoint is never permission to simulate keystrokes. A fresh
/// provider read must identify the exact request that issued the action.
pub(super) fn answer(
    shared: &Shared,
    answer: &ApprovalAnswer,
    instance: Option<&str>,
) -> io::Result<bool> {
    let id = &answer.id;
    let (api, pid, expected) = {
        let host = lock(shared)?;
        let Some((api, pid, _)) = host.answers_of(id) else {
            return Ok(false);
        };
        let pid = pid.ok_or_else(approval::gone)?;
        let entry = host.shown_http_ask(id).ok_or_else(approval::gone)?;
        let token = instance.ok_or_else(approval::gone)?;
        if answer.target.as_ref() != Some(&entry.target)
            || host.wait_instance(id).as_deref() != Some(token)
        {
            return Err(approval::gone());
        }
        (api, pid, entry.clone())
    };
    approval::verify(answer, &visible(&expected.ask))?;
    if answer.always && expected.ask.always.is_empty() {
        return Err(io::Error::other(t!("这个审批没有「不再询问」这一项")));
    }
    let endpoint = cli_http::endpoint(api, pid)
        .filter(|current| current == &expected.endpoint)
        .ok_or_else(approval::gone)?;
    let pending = cli_http::pending_approval(api, &endpoint, &expected.sessions)?;
    if pending.as_ref() != Some(&expected.ask) {
        lock(shared)?.http_ask_read(shared, id, true)?;
        return Err(approval::gone());
    }
    let started = Instant::now();
    {
        let mut host = lock(shared)?;
        if host.wait_instance(id).as_deref() != instance
            || !host
                .shown_http_ask(id)
                .is_some_and(|entry| entry.instance == expected.instance)
            || !host.confirmed_pid(id, pid)
        {
            return Err(approval::gone());
        }
        if !host.http_asks.get_mut(id).is_some_and(ScopedAsk::take) {
            return Err(approval::gone());
        }
    }
    cli_http::reply(api, &endpoint, &expected.ask, answer.allow, answer.always)?;
    lock(shared)?.finish_http(id, expected.instance, started);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_approval_requires_the_current_conversation_and_turn() {
        let (mut host, root) = super::super::tests::fixture();
        let terminal = "t";
        let session = super::super::tests::session;
        host.workspace.agent_sessions = vec![
            session("B", 0, Some(terminal), true).into(),
            session("C", 0, None, false).into(),
        ];
        let before_turn = host.approval_target(terminal).unwrap();
        assert!(before_turn.turn.is_empty());
        let read = |shared: &Shared, target: ControlTarget| {
            super::super::client::dispatch(
                shared,
                Request::ReadApproval {
                    id: terminal.into(),
                    target,
                },
            )
        };
        let cache = |host: &mut Host, question: &str| {
            let screen = crate::screen_rules::explain(
                crate::screen_rules::default_rules(),
                "Do you want to proceed?\n> 1. Yes\n  2. No",
            );
            assert!(screen.waiting());
            host.set_screen_wait(terminal, Some(screen)).unwrap();
            let owner = host.workspace.current_agent(terminal).unwrap().clone();
            host.bind_process(std::process::id(), terminal, &owner.id);
            let sessions = host.approval_sessions(&owner).map(str::to_owned).collect();
            host.set_http_ask(
                terminal.into(),
                ScopedAsk {
                    target: host.approval_target(terminal).unwrap(),
                    sessions,
                    ask: Asked {
                        scope: [0; 32],
                        id: "fixture".into(),
                        session: host
                            .workspace
                            .current_agent(terminal)
                            .unwrap()
                            .cli_session_id
                            .clone(),
                        question: question.into(),
                        kind: "fixture".into(),
                        menu_pattern: None,
                        notice_path: None,
                        always: String::new(),
                    },
                    instance: uuid::Uuid::new_v4(),
                    delivery: Delivery::Offered,
                    endpoint: cli_http::fixture_endpoint(),
                    run: host.run_token(terminal).unwrap().into(),
                    notification: None,
                },
            );
        };
        cache(&mut host, "Only B before its first turn");
        let shared = Arc::new(Mutex::new(host));
        let Reply::Approval(ask) = read(&shared, before_turn.clone()).unwrap() else {
            panic!("the current approval should open");
        };
        assert_eq!(ask.subject, "Only B before its first turn");

        let b = {
            let mut host = lock(&shared).unwrap();
            host.workspace.content.insert(
                "B".into(),
                Arc::new(Content {
                    turn_key: "next".into(),
                    ..Content::default()
                }),
            );
            assert!(
                host.http_ask(terminal).is_none(),
                "an earlier turn's HTTP result"
            );
            host.approval_target(terminal).unwrap()
        };
        assert!(read(&shared, before_turn).is_err());
        let first = lock(&shared).unwrap().http_asks[terminal].clone();
        assert!(first.target.can_check_next_approval(&b));
        let c = {
            let mut host = lock(&shared).unwrap();
            host.workspace.agent_sessions[0].current = false;
            host.workspace.agent_sessions[1] = session("C", 0, Some(terminal), true).into();
            cache(&mut host, "Only C");
            host.approval_target(terminal).unwrap()
        };
        assert!(
            !first.target.can_check_next_approval(&c),
            "another conversation"
        );
        let mut known = first;
        known.target.turn = "earlier".into();
        assert!(
            !known.target.can_check_next_approval(&b),
            "another known turn"
        );
        assert!(read(&shared, b).is_err());
        let Reply::Approval(ask) = read(&shared, c).unwrap() else {
            panic!("the new conversation owns its approval");
        };
        assert_eq!(ask.subject, "Only C");
        {
            let mut host = lock(&shared).unwrap();
            host.workspace.content.insert(
                "C".into(),
                Arc::new(Content {
                    subagents: vec![fibo_core::content::Subagent {
                        id: "new-live-child".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
            );
            assert!(
                host.http_approval(terminal).is_none(),
                "new child invalidates the old result"
            );
            cache(&mut host, "C after the child started");
            assert_eq!(
                host.http_approval(terminal).unwrap().subject,
                "C after the child started"
            );
            host.answer_screen_wait(terminal, Instant::now()).unwrap();
            assert!(host.http_approval(terminal).is_none());
        }
        drop(shared);
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod provider_tests;
