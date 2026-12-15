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

#[derive(Clone, PartialEq, Eq)]
pub(super) struct ScopedAsk {
    target: ControlTarget,
    sessions: Vec<String>,
    ask: Asked,
    notification: Option<notification::Action>,
    /// A display key after a distinct API request replaces one answered by a notification.
    next_notification: Option<String>,
}

impl ScopedAsk {
    fn new(target: ControlTarget, sessions: Vec<String>, ask: Asked) -> Self {
        Self {
            target,
            sessions,
            ask,
            notification: None,
            next_notification: None,
        }
    }

    fn same_instance(&self, other: &Self) -> bool {
        self.target == other.target
            && self.ask.id == other.ask.id
            && self.ask.session == other.ask.session
    }

    fn same_request(&self, other: &Self) -> bool {
        self.target == other.target && self.sessions == other.sessions && self.ask == other.ask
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

    fn shown_http_ask(&self, terminal: &str) -> Option<&ScopedAsk> {
        self.screen_waits
            .get(terminal)
            .filter(|seen| seen.waiting())?;
        let entry = self.http_asks.get(terminal)?;
        let owner = self.workspace.current_agent(terminal)?;
        (self.approval_target(terminal).as_ref() == Some(&entry.target)
            && self
                .approval_sessions(owner)
                .eq(entry.sessions.iter().map(String::as_str))
            && !entry.answered_notification())
        .then_some(entry)
    }

    pub(super) fn http_ask(&self, terminal: &str) -> Option<&Asked> {
        self.shown_http_ask(terminal).map(|entry| &entry.ask)
    }

    pub(super) fn http_approval(&self, terminal: &str) -> Option<fibo_remote::protocol::Ask> {
        self.http_ask(terminal).map(visible)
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

    fn answers_of(&self, terminal: &str) -> Option<(&'static Answers, Option<u32>, &AgentSession)> {
        let s = self.workspace.current_agent(terminal)?;
        let api = crate::agents::adapter(s.runtime).answers()?;
        let pid = self
            .agent_pids
            .iter()
            .find(|(_, p)| p.session == s.id)
            .map(|(p, _)| *p);
        Some((api, pid, s))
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
        } else if !self.http_asks.get(id).is_some_and(|entry| {
            entry.used_notification() && self.approval_target(id).as_ref() == Some(&entry.target)
        }) && self.http_asks.remove(id).is_some()
        {
            let next = self.workspace.clone();
            self.commit(next)?;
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
            .filter(|entry| entry.answered_notification())?;
        if self.approval_target(id).as_ref() != Some(&entry.target) {
            self.http_asks.remove(id);
            return None;
        }
        let (_, pid, agent) = self.answers_of(id)?;
        let pid = pid?;
        let endpoint = entry.answered_endpoint(pid)?;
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
                let (target, api, pid, sessions, action) = {
                    let Ok(host) = lock(&shared) else { return };
                    let Some(target) = host.approval_target(&id) else {
                        return;
                    };
                    let Some((api, pid, owner)) = host.answers_of(&id) else {
                        return;
                    };
                    let sessions: Vec<_> =
                        host.approval_sessions(owner).map(str::to_owned).collect();
                    let action = host
                        .http_asks
                        .get(&id)
                        .filter(|entry| entry.notification.is_some())
                        .cloned();
                    (target, api, pid, sessions, action)
                };
                if followup
                    .as_ref()
                    .is_some_and(|(_, original, _)| Some(*original) != pid)
                {
                    return;
                }
                let Some(pid) = pid else {
                    drop(shared);
                    thread::sleep(Duration::from_secs(1));
                    continue;
                };
                let endpoint = match followup.as_ref() {
                    Some((_, _, expected)) => cli_http::notification_endpoint(api, pid)
                        .filter(|current| current == expected),
                    None => cli_http::endpoint(api, pid),
                };
                let asked = match endpoint.map(|at| cli_http::pending_approval(api, &at, &sessions))
                {
                    Some(Ok(asked)) => asked,
                    // An unreachable API has not said the offered request is gone.
                    _ if action.is_some() => return,
                    _ => None,
                };
                let Ok(mut host) = lock(&shared) else { return };
                if host.approval_target(&id).as_ref() != Some(&target)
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
                            .is_some_and(|seen| seen.waiting()))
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
                if previous.filter(|entry| entry.notification.is_some()) != action.as_ref() {
                    return;
                }
                let previous = previous.filter(|entry| entry.target == target);
                if followup.is_some() && !previous.is_some_and(ScopedAsk::answered_notification) {
                    return;
                }
                let changed = match asked {
                    Some(ask) => {
                        let mut entry = ScopedAsk::new(target, sessions, ask);
                        if previous.is_some_and(|current| {
                            current.same_request(&entry)
                                || (current.used_notification() && current.same_instance(&entry))
                        }) {
                            false
                        } else {
                            if let Some(current) = previous {
                                entry.next_notification = if current.same_instance(&entry) {
                                    current.next_notification.clone()
                                } else if current.used_notification() {
                                    Some(uuid::Uuid::new_v4().simple().to_string())
                                } else {
                                    None
                                };
                            }
                            host.http_asks.insert(id.clone(), entry);
                            true
                        }
                    }
                    None if previous.is_some_and(ScopedAsk::used_notification) => false,
                    None => host.http_asks.remove(&id).is_some(),
                };
                if changed {
                    let result = if let Some((seen, _, _)) = followup.filter(|_| {
                        !host
                            .screen_waits
                            .get(&id)
                            .is_some_and(|screen| screen.waiting())
                    }) {
                        host.set_screen_wait(&id, Some(seen))
                    } else {
                        let next = host.workspace.clone();
                        host.commit(next)
                    };
                    if let Err(e) = result {
                        eprintln!("cli api: {e}");
                    }
                }
                return;
            }
        })
    }
    /// What the API said, over the card's approval.
    pub(super) fn overlay_http_ask(&self, terminal: &str, c: &mut Content) {
        if let Some(entry) = self.shown_http_ask(terminal) {
            let a = &entry.ask;
            c.approval = a.question.clone();
            c.approval_kind = a.kind.clone();
            c.approval_always = a.always.clone();
            c.approval_notification = entry.next_notification.clone();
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

/// Answers through the API, `None` when this CLI has none: the screen's keys then. Asks again
/// first: `question` must still be what it asks, so an answer never lands on a newer one.
pub(super) fn answer(shared: &Shared, answer: &ApprovalAnswer) -> Option<io::Result<()>> {
    let id = answer.id.as_str();
    let (api, pid, target, sessions) = {
        let host = lock(shared).ok()?;
        let (api, pid, owner) = host.answers_of(id)?;
        let target = host.approval_target(id)?;
        if answer
            .target
            .as_ref()
            .is_some_and(|expected| expected != &target)
        {
            return Some(Err(approval::gone()));
        }
        let sessions: Vec<_> = host.approval_sessions(owner).map(str::to_owned).collect();
        (api, pid, target, sessions)
    };
    let at = pid.and_then(|pid| cli_http::endpoint(api, pid))?;
    Some((|| {
        let asked = cli_http::pending_approval(api, &at, &sessions)?.ok_or_else(approval::gone)?;
        approval::verify(answer, &visible(&asked))?;
        if answer.always && asked.always.is_empty() {
            return Err(io::Error::other(t!("这个审批没有「不再询问」这一项")));
        }
        {
            let host = lock(shared)?;
            if host.approval_target(id).as_ref() != Some(&target)
                || !host.answers_of(id).is_some_and(|(_, p, owner)| {
                    p == pid
                        && host
                            .approval_sessions(owner)
                            .eq(sessions.iter().map(String::as_str))
                })
            {
                return Err(approval::gone());
            }
        }
        let started = Instant::now();
        cli_http::reply(api, &at, &asked.id, answer.allow, answer.always)?;
        let mut host = lock(shared)?;
        if host.approval_target(id).as_ref() == Some(&target)
            && match host.http_ask(id) {
                Some(current) => current == &asked,
                None => answer.target.is_none(),
            }
        {
            approval::finish_display(&mut host, id, started);
        }
        Ok(())
    })())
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
            host.screen_waits.insert(terminal.into(), screen);
            let owner = host.workspace.current_agent(terminal).unwrap();
            let sessions = host.approval_sessions(owner).map(str::to_owned).collect();
            host.http_asks.insert(
                terminal.into(),
                ScopedAsk {
                    target: host.approval_target(terminal).unwrap(),
                    sessions,
                    ask: Asked {
                        id: "fixture".into(),
                        session: host
                            .workspace
                            .current_agent(terminal)
                            .unwrap()
                            .cli_session_id
                            .clone(),
                        question: question.into(),
                        kind: "fixture".into(),
                        notice_path: None,
                        always: String::new(),
                    },
                    notification: None,
                    next_notification: None,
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
        let c = {
            let mut host = lock(&shared).unwrap();
            host.workspace.agent_sessions[0].current = false;
            host.workspace.agent_sessions[1] = session("C", 0, Some(terminal), true).into();
            cache(&mut host, "Only C");
            host.approval_target(terminal).unwrap()
        };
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
