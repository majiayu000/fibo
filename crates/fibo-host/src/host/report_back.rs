//! `fibo run`'s report back: an Agent started for another one reports each turn it
//! ends (done, a question for the user, an error) into its starter's input, wrapped as
//! `<fibo from=…>` so the starter knows it is not the user speaking. A report waits
//! while the starter is working or waiting on the user, and goes in once it is idle.
//!
//! Links and waiting reports follow a live host takeover and end when either terminal
//! exits or its starter no longer owns the parent terminal. What 总管 started reports to 总管,
//! whoever that is by then: its reports wait while nobody is, and through a handover
//! (docs/decisions/2026-12-30-manager-handover.md).
use fibo_core::content::{now, Turn};
use fibo_core::hook::Event;
use fibo_core::model::{Manager, ProcessState, Workspace, MANAGER_SPACE};
use fibo_core::protocol::{
    ControlTarget, HandedReport, HandedReportQueue, HandedReports, ReportLink, ReportRecipient,
};
use fibo_core::status;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::Arc;

/// A report longer than this is cut; the starter can `fibo read` the rest.
const LONGEST: usize = 6000;
/// Reports for a starter that never goes idle; past this the oldest goes.
const QUEUE: usize = 20;
/// The same for 总管, which may be away for a while.
const OFFICE_QUEUE: usize = 100;
/// A report held back by half-typed words in its starter's input is tried again this often.
pub(super) const DRAFT_AGAIN: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Default)]
pub(super) struct ReportBack {
    links: HashMap<String, ReportLink>,
    outbox: HashMap<ReportRecipient, Outbox>,
}

#[derive(Default)]
struct Outbox {
    reports: VecDeque<Arc<HandedReport>>,
    sending: bool,
}

pub(super) struct Delivery {
    to: ReportRecipient,
    terminal: String,
    pub(super) target: ControlTarget,
    report: Arc<HandedReport>,
}

impl Delivery {
    pub(super) fn terminal(&self) -> &str {
        &self.terminal
    }

    pub(super) fn text(&self) -> &str {
        &self.report.text
    }
}

fn still_bound(parent: &ReportRecipient, w: &Workspace) -> bool {
    w.current_agent(&parent.terminal)
        .is_some_and(|s| s.id == parent.session)
}

/// 总管 as somebody to report to. No terminal is called this, so a host from before it drops
/// these links as it does any whose parent is gone.
fn office() -> ReportRecipient {
    ReportRecipient {
        terminal: MANAGER_SPACE.into(),
        session: String::new(),
    }
}
fn is_office(to: &ReportRecipient) -> bool {
    to.terminal == MANAGER_SPACE
}
/// Who reads what is sent to `to` now: the terminal and its conversation. Nobody while 总管
/// has no conversation, and while another one checks what it takes over: what comes in then
/// is not on the sheet it was given.
fn reads(to: &ReportRecipient, w: &Workspace) -> Option<(String, String)> {
    if !is_office(to) {
        return Some((to.terminal.clone(), to.session.clone()));
    }
    if (w.handover()).is_some_and(|h| !h.stand(w, now()).needs_you()) {
        return None;
    }
    match w.manager() {
        Manager::Up {
            terminal,
            session: Some(s),
        } => Some((terminal.id.clone(), s.id.clone())),
        _ => None,
    }
}

impl ReportBack {
    /// Fibo's own words to 总管, whoever it is, in turn with the reports.
    pub(super) fn tell_manager(&mut self, text: String) {
        let queue = self.outbox.entry(office()).or_default();
        queue.reports.push_back(Arc::new(HandedReport {
            child: MANAGER_SPACE.into(),
            text,
        }));
    }
    /// How many of them wait.
    pub(super) fn for_manager(&self) -> usize {
        self.outbox.get(&office()).map_or(0, |q| q.reports.len())
    }
    /// What a host from before `office` wrote down: that terminal was 总管's.
    fn move_to_office(&mut self, w: &Workspace) {
        for link in self.links.values_mut() {
            if w.is_manager_terminal(&link.parent.terminal) {
                link.parent = office();
            }
        }
        let own: Vec<_> = (self.outbox.keys())
            .filter(|to| w.is_manager_terminal(&to.terminal))
            // One being typed there is settled under the name it was sent with.
            .filter(|to| !self.outbox[*to].sending)
            .cloned()
            .collect();
        for to in own {
            let reports = self.outbox.remove(&to).map(|q| q.reports);
            let queue = self.outbox.entry(office()).or_default();
            queue.reports.extend(reports.into_iter().flatten());
        }
    }
    /// From now on `child` reports only to the conversation the caller selected.
    pub(super) fn link(
        &mut self,
        w: &Workspace,
        child: &str,
        parent: &str,
        session: &str,
    ) -> io::Result<()> {
        let parent = ReportRecipient {
            terminal: parent.into(),
            session: session.into(),
        };
        if !still_bound(&parent, w) {
            return Err(io::Error::other(t!(
                "原来的父对话已不在这个终端，未设置自动汇报"
            )));
        }
        // Registered to the position from the start: this one may be replaced any time.
        let parent = match w.is_manager_terminal(&parent.terminal) {
            true => office(),
            false => parent,
        };
        let now = turn_end(w, child, is_office(&parent));
        self.links.insert(
            child.into(),
            ReportLink {
                parent,
                last: now.as_ref().map(|(key, _, _)| key.clone()),
                said: now.map(|(_, text, _)| text),
            },
        );
        Ok(())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.links.is_empty() && self.outbox.is_empty()
    }

    pub(super) fn is_sending(&self) -> bool {
        self.outbox.values().any(|queue| queue.sending)
    }

    /// Called with the host locked after all paste/submit attempts have settled. A success
    /// or an uncertain partial write has already been removed. An unwritten report waits.
    pub(super) fn handoff(&self) -> Option<HandedReports> {
        debug_assert!(!self.is_sending());
        if self.is_empty() {
            return None;
        }
        Some(HandedReports {
            links: self.links.clone(),
            queued: self
                .outbox
                .iter()
                .map(|(parent, queue)| HandedReportQueue {
                    parent: parent.clone(),
                    reports: queue
                        .reports
                        .iter()
                        .map(|report| (**report).clone())
                        .collect(),
                })
                .collect(),
        })
    }

    pub(super) fn from_handoff(handoff: Option<HandedReports>) -> Self {
        let Some(handoff) = handoff else {
            return Self::default();
        };
        Self {
            links: handoff.links,
            outbox: handoff
                .queued
                .into_iter()
                .map(|queue| {
                    (
                        queue.parent,
                        Outbox {
                            reports: queue.reports.into_iter().map(Arc::new).collect(),
                            sending: false,
                        },
                    )
                })
                .collect(),
        }
    }

    /// Reserve one report per idle parent. Input and submit can block off the host lock.
    pub(super) fn plan(&mut self, w: &Workspace) -> Vec<Delivery> {
        let running = |id: &str| {
            w.terminals
                .iter()
                .any(|t| t.id == id && t.state == ProcessState::Running)
        };
        self.move_to_office(w);
        let available = |parent: &ReportRecipient| {
            is_office(parent) || running(&parent.terminal) && still_bound(parent, w)
        };
        self.links
            .retain(|child, l| running(child) && available(&l.parent));
        self.outbox.retain(|parent, queue| {
            if available(parent) {
                return !queue.reports.is_empty();
            }
            for report in &queue.reports {
                log::warn!(
                    "report from {} to {}: original parent conversation left its terminal",
                    report.child,
                    parent.session
                );
            }
            false
        });
        for (child, link) in self.links.iter_mut() {
            let Some((key, text, event)) = turn_end(w, child, is_office(&link.parent)) else {
                continue;
            };
            if link.last.as_ref() == Some(&key) {
                continue;
            }
            link.last = Some(key);
            if event != Event::Waiting && link.said.as_ref() == Some(&text) {
                continue;
            }
            link.said = Some(text.clone());
            let queue = self.outbox.entry(link.parent.clone()).or_default();
            let room = match is_office(&link.parent) {
                true => OFFICE_QUEUE,
                false => QUEUE,
            };
            if queue.reports.len() >= room {
                // Leave the report already handed to a writer in the queue until its receipt.
                if let Some(dropped) = queue.reports.remove(usize::from(queue.sending)) {
                    log::warn!(
                        "report from {} to {}: report queue is full",
                        dropped.child,
                        link.parent.terminal
                    );
                }
            }
            queue.reports.push_back(Arc::new(HandedReport {
                child: child.clone(),
                text,
            }));
        }
        self.outbox
            .iter_mut()
            .filter_map(|(parent, queue)| {
                if queue.sending {
                    return None;
                }
                let (terminal, session) = reads(parent, w).filter(|(t, _)| idle(w, t))?;
                let report = Arc::clone(queue.reports.front()?);
                queue.sending = true;
                Some(Delivery {
                    to: parent.clone(),
                    target: ControlTarget {
                        turn: w.current_turn(&session).unwrap_or_default().into(),
                        session,
                    },
                    terminal,
                    report,
                })
            })
            .collect()
    }

    /// Match the receipt to the attempted head, even if the terminal was rebound and a
    /// new queue for the same session opened meanwhile.
    pub(super) fn finish(&mut self, delivery: Delivery, result: io::Result<()>) {
        let Some(queue) = self.outbox.get_mut(&delivery.to) else {
            return;
        };
        if !queue
            .reports
            .front()
            .is_some_and(|head| Arc::ptr_eq(head, &delivery.report))
        {
            return;
        }
        queue.sending = false;
        if let Err(e) = result {
            if super::client::not_typed_error(&e) {
                return;
            }
            log::warn!(
                "report from {} to {}: delivery not confirmed ({e}); inspect the child with fibo read {}",
                delivery.report.child, delivery.to.session, delivery.report.child,
            );
        }
        queue.reports.pop_front();
        if queue.reports.is_empty() {
            self.outbox.remove(&delivery.to);
        }
    }
}

/// The turn end `child`'s Agent shows now, keyed so each is reported once, and its report.
/// `manager`: 总管 reads it, whose answers for the user Fibo shows them first.
fn turn_end(w: &Workspace, child: &str, manager: bool) -> Option<(String, String, Event)> {
    let s = w.current_agent(child)?;
    let c = w.content.get(&s.id)?;
    let event = crate::plugin_hooks::event(status::of(w, s, now()), c.turn)?;
    let agent = s.runtime.name();
    let (body, hint) = match event {
        Event::Done => (
            // The turn ended before its reply was read: report it once the reply is.
            match c.last_reply.trim() {
                "" => return None,
                reply => reply.to_owned(),
            },
            t!("要它接着做：fibo prompt {child} \"…\"；看画面：fibo read {child}", child),
        ),
        Event::Waiting if manager => (
            t!("它在等回答：{question}", question = c.waiting.trim()),
            t!(
                "看画面：fibo read {child}；用户说过怎么定的，就 fibo prompt {child} --force \"…\"，Fibo 给用户看过、准了才发；没说过就先问用户", child
            ),
        ),
        Event::Waiting => (
            t!("它在等回答：{question}", question = c.waiting.trim()),
            t!(
                "看画面：fibo read {child}；替它回答前先问用户，用户同意后 fibo prompt {child} --force \"…\"", child
            ),
        ),
        Event::Error => (
            t!("出错了：{error}", error = c.error.trim()),
            t!("看画面：fibo read {child}", child),
        ),
        Event::Started | Event::CommandDone | Event::CommandFailed => return None,
    };
    let note = t!(
        "这是你用 fibo run 派出去的 {agent} 的汇报，不是用户说的话。{hint}",
        agent,
        hint
    );
    let text = format!(
        "<fibo from=\"{child}\" agent=\"{agent}\" event=\"{}\">\n{}\n</fibo>\n{note}",
        event.name(),
        clean(&body),
    );
    Some((c.event_key(event), text, event))
}

/// One paste's worth of plain text: no control characters but line breaks and tabs.
fn clean(text: &str) -> String {
    let mut out: String = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .take(LONGEST)
        .collect();
    if text.chars().count() > LONGEST {
        out.push_str(t!("\n…（太长，后面截掉了）"));
    }
    out
}

pub(super) fn idle(w: &Workspace, terminal: &str) -> bool {
    let Some(s) = w.current_agent(terminal) else {
        return false;
    };
    w.content.get(&s.id).is_none_or(|c| {
        !matches!(c.turn, Turn::Running | Turn::Waiting)
            && !c.background.is_some_and(|b| b.keeps_working())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::agent::Agent;
    use fibo_core::content::Content;
    use fibo_core::model::*;

    fn terminal(id: &str) -> Terminal {
        let mut t: Terminal = serde_json::from_value(serde_json::json!({
            "id": id, "space": "s", "cwd": "/tmp", "argv": ["zsh"], "state": "Running",
        }))
        .unwrap();
        t.state = ProcessState::Running;
        t
    }
    fn session(id: &str, terminal: &str, runtime: Agent) -> AgentSession {
        AgentSession {
            id: id.into(),
            runtime,
            cli_session_id: id.into(),
            terminal: Some(terminal.into()),
            current: true,
            task: None,
            outcome: Outcome::Open,
            updated: now(),
            cwd: "/tmp".into(),
            transcript: String::new(),
            name: String::new(),
            binding: None,
        }
    }
    fn content(turn: Turn, reply: &str, started: u64) -> Content {
        Content {
            interactive: true,
            turn,
            turn_key: "k".into(),
            turn_started: started,
            last_reply: reply.into(),
            updated: now(),
            ..Default::default()
        }
    }
    fn workspace() -> Workspace {
        let mut w = Workspace {
            terminals: vec![terminal("parent"), terminal("child")],
            agent_sessions: vec![
                session("p", "parent", Agent::Claude).into(),
                session("c", "child", Agent::Codex).into(),
            ],
            ..Default::default()
        };
        w.content.insert(
            "p".into(),
            std::sync::Arc::new(content(Turn::Running, "", 1)),
        );
        w.content.insert(
            "c".into(),
            std::sync::Arc::new(content(Turn::Running, "", 1)),
        );
        w
    }

    #[test]
    fn a_finished_turn_waits_for_an_idle_starter_and_goes_in_once() {
        let mut w = workspace();
        let mut r = ReportBack::default();
        r.link(&w, "child", "parent", "p").unwrap();
        assert!(r.plan(&w).is_empty(), "nothing ended yet");
        // The child finishes while its starter is still working: it waits.
        w.content.insert(
            "c".into(),
            std::sync::Arc::new(content(Turn::Completed, "改好了，测试 12 个全过", 2)),
        );
        assert!(r.plan(&w).is_empty(), "the starter is busy");
        // The starter goes idle: the report goes in, wrapped, once.
        w.content.insert(
            "p".into(),
            std::sync::Arc::new(content(Turn::Completed, "", 1)),
        );
        let mut sent = r.plan(&w);
        assert_eq!(sent.len(), 1);
        let delivery = sent.pop().unwrap();
        assert_eq!(delivery.terminal(), "parent");
        let text = delivery.text();
        assert!(text.starts_with("<fibo from=\"child\" agent=\"Codex\" event=\"done\">\n改好了，测试 12 个全过\n</fibo>"), "{text}");
        assert!(text.contains("不是用户说的话") && text.contains("fibo prompt child"));
        assert!(
            r.plan(&w).is_empty(),
            "the previous attempt is still pending"
        );
        r.finish(delivery, Ok(()));
        assert!(r.plan(&w).is_empty(), "once");
        // The same turn read again under another key says the same: not sent twice.
        let mut reread = content(Turn::Completed, "改好了，测试 12 个全过", 2);
        reread.turn_key = "settled".into();
        w.content.insert("c".into(), std::sync::Arc::new(reread));
        assert!(r.plan(&w).is_empty(), "the same report again");
        // A turn that ended before its reply was read waits for the reply.
        w.content.insert(
            "c".into(),
            std::sync::Arc::new(content(Turn::Completed, "", 5)),
        );
        assert!(r.plan(&w).is_empty(), "no reply read yet");
        // Its next turn reports again.
        w.content.insert(
            "c".into(),
            std::sync::Arc::new(content(Turn::Completed, "第二轮", 3)),
        );
        assert!(r.plan(&w)[0].text().contains("第二轮"));
    }

    #[test]
    fn questions_are_reported_and_links_end_with_their_terminals() {
        let mut w = workspace();
        w.content.insert(
            "p".into(),
            std::sync::Arc::new(content(Turn::Completed, "", 1)),
        );
        let mut r = ReportBack::default();
        r.link(&w, "child", "parent", "p").unwrap();
        let mut asking = content(Turn::Waiting, "", 2);
        asking.waiting = "要覆盖 config.toml 吗？".into();
        asking.waiting_episode = 1;
        w.content.insert("c".into(), std::sync::Arc::new(asking));
        let mut sent = r.plan(&w);
        assert!(sent[0].text().contains("event=\"waiting\""));
        assert!(sent[0]
            .text()
            .contains("它在等回答：要覆盖 config.toml 吗？"));
        assert!(sent[0].text().contains("先问用户"));
        r.finish(sent.pop().unwrap(), Ok(()));
        assert!(r.plan(&w).is_empty(), "a redraw is not another report");
        Arc::make_mut(w.content.get_mut("c").unwrap()).begin_wait();
        let mut next = r.plan(&w);
        assert_eq!(
            next.len(),
            1,
            "an identical next question still needs a reply"
        );
        r.finish(next.pop().unwrap(), Ok(()));
        w.terminals.retain(|t| t.id != "child");
        r.plan(&w);
        assert!(r.is_empty(), "the child exited");
    }

    #[test]
    fn a_parent_replacement_cannot_receive_a_queued_report() {
        let mut w = workspace();
        let mut r = ReportBack::default();
        assert!(r.link(&w, "child", "parent", "replacement").is_err());
        r.link(&w, "child", "parent", "p").unwrap();
        w.content.insert(
            "c".into(),
            Arc::new(content(Turn::Completed, "original report", 2)),
        );
        assert!(r.plan(&w).is_empty(), "the original parent is working");
        assert_eq!(r.outbox.values().next().unwrap().reports.len(), 1);
        w.agent_sessions[0] = session("replacement", "parent", Agent::Claude).into();
        assert!(r.plan(&w).is_empty(), "the replacement parent is idle");
        assert!(r.is_empty());
    }

    #[test]
    fn only_a_refusal_known_to_precede_typing_leaves_a_report_to_retry() {
        let mut w = workspace();
        let mut r = ReportBack::default();
        r.link(&w, "child", "parent", "p").unwrap();
        w.content
            .insert("c".into(), Arc::new(content(Turn::Completed, "report", 2)));
        w.content
            .insert("p".into(), Arc::new(content(Turn::Completed, "", 1)));
        let attempt = r.plan(&w).pop().unwrap();
        r.finish(
            attempt,
            Err(super::super::client::not_typed(io::Error::other(
                "approval",
            ))),
        );
        let retry = r.plan(&w).pop().expect("nothing reached the PTY");
        assert!(retry.text().contains("report"));
        r.finish(retry, Err(io::Error::other("PTY read stopped midway")));
        assert!(
            r.plan(&w).is_empty(),
            "unknown partial input does not go in twice"
        );
    }

    #[test]
    fn a_handoff_moves_only_settled_writes_and_keeps_the_last_seen_turn() {
        let mut w = workspace();
        let mut old = ReportBack::default();
        old.link(&w, "child", "parent", "p").unwrap();
        w.content
            .insert("c".into(), Arc::new(content(Turn::Completed, "queued", 2)));
        w.content
            .insert("p".into(), Arc::new(content(Turn::Completed, "", 1)));
        let attempt = old.plan(&w).pop().unwrap();
        assert!(old.is_sending(), "the old host still owns the live attempt");
        old.finish(
            attempt,
            Err(super::super::client::not_typed(io::Error::other("busy"))),
        );
        assert!(!old.is_sending());
        let json = serde_json::to_vec(&old.handoff()).unwrap();
        let mut next = ReportBack::from_handoff(serde_json::from_slice(&json).unwrap());
        let retry = next.plan(&w).pop().expect("proved unwritten");
        assert!(retry.text().contains("queued"));
        next.finish(retry, Err(io::Error::other("unknown partial paste")));

        let mut next = ReportBack::from_handoff(next.handoff());
        assert!(
            next.plan(&w).is_empty(),
            "cannot duplicate an uncertain attempt"
        );
        w.content.insert(
            "c".into(),
            Arc::new(content(Turn::Completed, "a later answer", 3)),
        );
        let later = next.plan(&w).pop().expect("the child remains linked");
        assert!(later.text().contains("a later answer"));
        next.finish(later, Ok(()));
        assert!(
            ReportBack::from_handoff(next.handoff()).plan(&w).is_empty(),
            "cannot duplicate a completed attempt"
        );
    }

    /// 总管 in `old` with a child running, and `new` beside it once `taking` over.
    fn managed(taking: bool) -> Workspace {
        let mut w = workspace();
        w.agent_sessions.remove(0);
        w.spaces.push(Space {
            id: MANAGER_SPACE.into(),
            name: "总管".into(),
            cwd: "/r/manager".into(),
        });
        for id in ["old", "new"].into_iter().take(1 + usize::from(taking)) {
            w.terminals.push(terminal(id));
            w.tabs.push(Tab {
                id: format!("tab-{id}"),
                space: MANAGER_SPACE.into(),
                default_task: None,
                title: String::new(),
                layout: Some(fibo_core::layout::Layout::Leaf(id.into())),
            });
            let s = format!("s-{id}");
            w.agent_sessions.push(session(&s, id, Agent::Claude).into());
            w.content
                .insert(s, Arc::new(content(Turn::Completed, "", 1)));
        }
        w.manager_desk = Some(ManagerDesk {
            handover: taking.then(|| Handover {
                id: "3f2a9c".into(),
                from: "old".into(),
                to: "new".into(),
                agent: Agent::Codex,
                at: now(),
                until: now() + 120,
                left_out: vec![],
                tries: 0,
            }),
            ..Default::default()
        });
        w
    }
    fn finishes(w: &mut Workspace, said: &str, started: u64) {
        let done = content(Turn::Completed, said, started);
        w.content.insert("c".into(), Arc::new(done));
    }

    /// 2026-12-30: a worker finished right after another 总管 took over, and nobody was told.
    #[test]
    fn what_the_old_manager_started_reports_to_the_new_one() {
        let mut w = managed(false);
        let mut r = ReportBack::default();
        r.link(&w, "child", "old", "s-old").unwrap();
        // While one takes over: a report then is on no sheet, so neither gets it yet.
        w = managed(true);
        finishes(&mut w, "价格算对了", 2);
        assert!(r.plan(&w).is_empty(), "it waits for whoever is let in");
        assert_eq!(r.for_manager(), 1);
        // It took over; the old one and its terminal are gone.
        w.manager_desk.as_mut().unwrap().handover = None;
        w.tabs.retain(|t| t.id != "tab-old");
        w.terminals.retain(|t| t.id != "old");
        let mut sent = r.plan(&w);
        assert_eq!(sent.len(), 1);
        let delivery = sent.pop().unwrap();
        assert_eq!(
            (delivery.terminal(), &*delivery.target.session),
            ("new", "s-new")
        );
        assert!(delivery.text().contains("价格算对了"));
        r.finish(delivery, Ok(()));
        // And its next turn too, over a live takeover of the host.
        let json = serde_json::to_vec(&r.handoff()).unwrap();
        let mut r = ReportBack::from_handoff(serde_json::from_slice(&json).unwrap());
        finishes(&mut w, "第二轮", 3);
        assert_eq!(r.plan(&w)[0].terminal(), "new");
    }

    #[test]
    fn one_that_never_takes_over_leaves_the_reports_to_the_old_one() {
        let mut w = managed(true);
        let mut r = ReportBack::default();
        r.link(&w, "child", "old", "s-old").unwrap();
        finishes(&mut w, "价格算对了", 2);
        assert!(r.plan(&w).is_empty());
        let desk = w.manager_desk.as_mut().unwrap();
        desk.handover.as_mut().unwrap().until = 1;
        assert_eq!(r.plan(&w)[0].terminal(), "old", "it is still in office");
    }

    #[test]
    fn reports_wait_while_nobody_is_the_manager() {
        let mut w = managed(false);
        let mut r = ReportBack::default();
        r.link(&w, "child", "old", "s-old").unwrap();
        w.terminals.retain(|t| t.id != "old");
        w.tabs.clear();
        for n in 0..OFFICE_QUEUE as u64 + 3 {
            finishes(&mut w, &format!("第 {n} 轮"), 2 + n);
            assert!(r.plan(&w).is_empty());
        }
        assert_eq!(r.for_manager(), OFFICE_QUEUE, "bounded, the oldest go");
        w = managed(false);
        assert_eq!(r.plan(&w).len(), 1);
    }

    /// A host from before this handed over links to 总管's own terminal.
    #[test]
    fn links_an_older_host_kept_move_to_the_position() {
        let mut w = managed(false);
        let old = ReportRecipient {
            terminal: "old".into(),
            session: "s-old".into(),
        };
        let mut r = ReportBack::from_handoff(Some(HandedReports {
            links: [(
                "child".to_owned(),
                ReportLink {
                    parent: old.clone(),
                    last: None,
                    said: None,
                },
            )]
            .into(),
            queued: vec![HandedReportQueue {
                parent: old,
                reports: vec![HandedReport {
                    child: "child".into(),
                    text: "换之前攒下的".into(),
                }],
            }],
        }));
        w.content
            .insert("s-old".into(), Arc::new(content(Turn::Running, "", 1)));
        assert!(r.plan(&w).is_empty());
        w = managed(true);
        w.manager_desk.as_mut().unwrap().handover = None;
        let sent = r.plan(&w);
        assert_eq!(
            (sent[0].terminal(), sent[0].text()),
            ("new", "换之前攒下的")
        );
        assert_eq!(r.links["child"].parent, office());
    }

    #[test]
    fn a_question_tells_the_manager_that_fibo_asks_the_user() {
        let mut w = managed(false);
        let mut asking = content(Turn::Waiting, "", 2);
        asking.waiting = "覆盖吗？".into();
        w.content.insert("c".into(), Arc::new(asking));
        let hint = |manager| turn_end(&w, "child", manager).unwrap().1;
        assert!(hint(true).contains("Fibo 给用户看过"));
        assert!(hint(false).contains("替它回答前先问用户"));
    }

    #[test]
    fn a_report_is_plain_text_and_bounded() {
        assert_eq!(clean("a\x1b[31mb\u{7}\nc\td"), "a[31mb\nc\td");
        let long = "字".repeat(LONGEST + 5);
        let cut = clean(&long);
        assert!(cut.ends_with("后面截掉了）"));
        assert_eq!(cut.chars().filter(|c| *c == '字').count(), LONGEST);
    }
}
