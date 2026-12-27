//! What every frame asks of all the sessions, worked out once per snapshot and second.
//!
//! Terminal output draws the title row, the tabs and the status bar each frame, and each
//! of them used to walk every session: on a long-used install that was about a third of
//! the frame. All of it depends only on the workspace, the current second and the
//! terminals being resumed, so nothing here shows later than a fresh count would. The
//! decisions stay in core; this only remembers their answers.
use super::*;
use fibo_core::status;
use rustc_hash::{FxHashMap, FxHashSet};
use std::{cell::RefCell, rc::Rc};

/// Everything a set of facts was worked out from. Debug builds work them out again on
/// each use and fail on a difference, so an input missing here cannot go unnoticed.
#[derive(Debug, PartialEq, Eq)]
struct Inputs {
    second: u64,
    revision: u64,
    /// Scenes edit the workspace in place; a snapshot from the host changes the revision
    /// or is dropped by `FactsCache::forget`.
    sizes: [usize; 4],
    resumed: HashMap<String, String>,
}

/// Figures on an attended space's row. In the absence of a managed error or wait,
/// the first eligible status in workspace order supplies the dot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct SpaceCounts {
    pub(super) count: usize,
    pub(super) waiting: usize,
    pub(super) errors: usize,
    first: Option<Status>,
}

impl SpaceCounts {
    fn add(&mut self, managed: bool, status: Option<Status>) {
        self.count += 1;
        match status {
            Some(Status::Waiting) if managed => self.waiting += 1,
            Some(Status::Error) if managed => self.errors += 1,
            Some(status) if !matches!(status, Status::Waiting | Status::Error) => {
                self.first.get_or_insert(status);
            }
            _ => (),
        }
    }

    pub(super) fn group(self) -> Status {
        if self.errors > 0 {
            Status::Error
        } else if self.waiting > 0 {
            Status::Waiting
        } else {
            self.first.unwrap_or(Status::Stale)
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct FrameFacts {
    inputs: Inputs,
    /// A terminal's current sessions, in workspace order. Indexes into `agent_sessions`.
    current: FxHashMap<String, Vec<usize>>,
    /// The session each terminal ran latest, for a pane whose conversation has ended.
    latest: FxHashMap<String, usize>,
    needs_you: Vec<(usize, Status)>,
    /// Whether one that needs you asks, or failed: the color of 下一个要你的, which the title
    /// row draws every frame.
    pub(super) needs_asking: bool,
    pub(super) needs_failed: bool,
    /// How many sessions are not wrapped up on this machine (`status_group::unfinished`),
    /// open in a tab or not: 「本机 · N 个没收尾」 in the status bar, 「M 个空间 · N 个没收尾」
    /// at the sidebar's foot, and the number the board's heading says too (#520).
    pub(super) unfinished: usize,
    spaces: FxHashMap<String, SpaceCounts>,
    // Indexes into agent_sessions, in the order shown under 先不管.
    quiet_sessions: FxHashMap<String, Vec<usize>>,
    /// Same rows for the terminal-style count and the status popover, including
    /// jobs that are still working without a pane.
    working: Vec<usize>,
    /// The CLIs with a conversation going on in one of our terminals, each once.
    pub(super) running: Vec<Agent>,
}

/// `Workbench::facts` keeps its answer here until an input changes.
#[derive(Default)]
pub(super) struct FactsCache(RefCell<Option<Rc<FrameFacts>>>);

impl FactsCache {
    /// A snapshot can change what a session shows without a new revision: the host lays
    /// what it reads off terminal titles over each one it sends.
    pub(super) fn forget(&self) {
        self.0.take();
    }
}

impl FrameFacts {
    fn work_out(w: &Workspace, inputs: Inputs) -> Self {
        let now = inputs.second;
        let mut unfinished = 0;
        let mut working = Vec::new();
        let mut current: FxHashMap<String, Vec<usize>> = FxHashMap::default();
        let mut latest: FxHashMap<String, usize> = FxHashMap::default();
        let mut newest: FxHashMap<&str, u64> = FxHashMap::default();
        let mut needs_you = Vec::new();
        let mut running = Vec::new();
        let mut spaces: FxHashMap<String, SpaceCounts> = FxHashMap::default();
        let mut quiet_sessions: FxHashMap<String, Vec<usize>> = FxHashMap::default();
        let lost: FxHashSet<&str> = w
            .lost_agents
            .values()
            .flatten()
            .map(String::as_str)
            .collect();
        for (index, s) in w.agent_sessions.iter().enumerate() {
            if let Some(terminal) = s.terminal.as_deref() {
                if s.current {
                    current.entry(terminal.to_owned()).or_default().push(index);
                    if !running.contains(&s.runtime) {
                        running.push(s.runtime);
                    }
                }
                let updated = w.session_updated(s);
                // The last of equals, as `max_by_key` picks.
                if newest.get(terminal).is_none_or(|best| updated >= *best) {
                    newest.insert(terminal, updated);
                    latest.insert(terminal.to_owned(), index);
                }
            }
            if w.needs_you(s, now) {
                needs_you.push((index, status::of(w, s, now)));
            }
            if fibo_core::status_group::unfinished(w, s, now) {
                unfinished += 1;
            }
            if sessions::automation_hidden_in(w, s).is_some() {
                continue;
            }
            let open = || sessions::session_open_in(w, &inputs.resumed, s);
            if !w.quiet_spaces.is_empty()
                && let Some(home) = w.session_home(s).filter(|home| w.space_quiet(home))
            {
                if lost.contains(s.id.as_str()) || open() {
                    quiet_sessions
                        .entry(home.to_owned())
                        .or_default()
                        .push(index);
                }
                continue;
            }
            let space = if open() { w.session_space(s) } else { None };
            let managed = s.managed() || w.background_job(s).is_some();
            let status = ((managed || space.is_some()) && s.outcome.needs_review(now))
                .then(|| fibo_core::status::of(w, s, now));
            if let Some(space) = space {
                spaces
                    .entry(space.to_owned())
                    .or_default()
                    .add(managed, status);
            }
            if managed && status.is_some_and(Status::moving) {
                working.push(index);
            }
        }
        for rows in quiet_sessions.values_mut() {
            rows.sort_by_key(|&index| {
                let s = &w.agent_sessions[index];
                (
                    !status::asks_for_you(w, s, now),
                    std::cmp::Reverse(w.session_updated(s)),
                )
            });
        }
        let needs_asking = needs_you.iter().any(|(_, g)| *g == Status::Waiting);
        let needs_failed = needs_you.iter().any(|(_, g)| *g == Status::Error);
        Self {
            inputs,
            current,
            latest,
            needs_you,
            needs_asking,
            needs_failed,
            unfinished,
            spaces,
            quiet_sessions,
            working,
            running,
        }
    }

    pub(super) fn space_counts(&self, id: &str) -> SpaceCounts {
        self.spaces.get(id).copied().unwrap_or_default()
    }

    pub(super) fn quiet_space_sessions<'a>(
        &self,
        w: &'a Workspace,
        id: &str,
    ) -> Vec<&'a AgentSession> {
        self.quiet_sessions
            .get(id)
            .into_iter()
            .flatten()
            .map(|&index| &*w.agent_sessions[index])
            .collect()
    }

    pub(super) fn current_agent<'a>(
        &self,
        w: &'a Workspace,
        terminal: &str,
    ) -> Option<&'a AgentSession> {
        w.agent_sessions
            .get(*self.current.get(terminal)?.first()?)
            .map(|s| &**s)
    }

    fn latest<'a>(&self, w: &'a Workspace, terminal: &str) -> Option<&'a AgentSession> {
        w.agent_sessions
            .get(*self.latest.get(terminal)?)
            .map(|s| &**s)
    }

    fn pane_agent(
        &self,
        w: &Workspace,
        recognized: &HashMap<String, Agent>,
        terminal: &str,
    ) -> Option<Agent> {
        self.current_agent(w, terminal)
            .map(|s| s.runtime)
            .or_else(|| recognized.get(terminal).copied())
            .or_else(|| self.latest(w, terminal).map(|s| s.runtime))
    }

    fn current_on<'a>(&self, w: &'a Workspace, terminals: &[String]) -> Vec<&'a AgentSession> {
        let mut at: Vec<usize> = terminals
            .iter()
            .filter_map(|terminal| self.current.get(terminal))
            .flatten()
            .copied()
            .collect();
        at.sort_unstable();
        at.dedup();
        at.into_iter()
            .filter_map(|index| w.agent_sessions.get(index).map(|s| &**s))
            .collect()
    }

    fn needs_you<'a>(&self, w: &'a Workspace) -> Vec<&'a AgentSession> {
        self.needs_you
            .iter()
            .map(|&(i, _)| &*w.agent_sessions[i])
            .collect()
    }

    pub(super) fn working<'a>(&self, w: &'a Workspace) -> Vec<&'a AgentSession> {
        self.working
            .iter()
            .map(|&i| &*w.agent_sessions[i])
            .collect()
    }

    /// First questions can appear on a resumed session without a workspace revision.
    /// Replace its old glyph rather than counting the same session twice.
    pub(super) fn glyph_counts(
        &self,
        w: &Workspace,
        seen: &fibo_core::protocol::RecognitionStatus,
    ) -> [(Status, usize); 5] {
        let mut prompts = seen.first_asks();
        prompts.retain(|t| status::first_ask_visible(w, t));
        let prompted = |i: usize| {
            let s = &w.agent_sessions[i];
            !prompts.is_empty()
                && s.current
                && s.terminal.as_deref().is_some_and(|t| prompts.contains(t))
        };
        let mut waiting = prompts.len();
        let (mut failed, mut review, mut paused) = (0, 0, 0);
        for &(i, group) in &self.needs_you {
            if prompted(i) {
                continue;
            }
            match group {
                Status::Waiting => waiting += 1,
                Status::Error => failed += 1,
                Status::Review => review += 1,
                Status::Paused => paused += 1,
                _ => (),
            }
        }
        let working = if prompts.is_empty() {
            self.working.len()
        } else {
            self.working.iter().filter(|&&i| !prompted(i)).count()
        };
        [
            (Status::Waiting, waiting),
            (Status::Error, failed),
            (Status::Running, working),
            (Status::Review, review),
            (Status::Paused, paused),
        ]
    }
}

fn inputs(w: &Workspace, resumed: &HashMap<String, String>, second: u64) -> Inputs {
    Inputs {
        second,
        revision: w.revision,
        sizes: [
            w.agent_sessions.len(),
            w.terminals.len(),
            w.tabs.len(),
            w.content.len(),
        ],
        resumed: resumed.clone(),
    }
}

impl Workbench {
    pub(super) fn facts(&self) -> Rc<FrameFacts> {
        let w = &self.workspace;
        let second = now();
        let sizes = [
            w.agent_sessions.len(),
            w.terminals.len(),
            w.tabs.len(),
            w.content.len(),
        ];
        if let Some(facts) = self.facts.0.borrow().as_ref()
            && facts.inputs.second == second
            && facts.inputs.revision == w.revision
            && facts.inputs.sizes == sizes
            && facts.inputs.resumed == self.resuming.resumed
        {
            debug_assert_eq!(
                **facts,
                FrameFacts::work_out(w, inputs(w, &self.resuming.resumed, second)),
                "stale frame facts"
            );
            return facts.clone();
        }
        let inputs = inputs(w, &self.resuming.resumed, second);
        let facts = Rc::new(FrameFacts::work_out(w, inputs));
        *self.facts.0.borrow_mut() = Some(facts.clone());
        facts
    }

    /// `Workspace::current_agent`, without looking through every session.
    pub(super) fn current_agent(&self, terminal: &str) -> Option<&AgentSession> {
        self.facts().current_agent(&self.workspace, terminal)
    }

    /// The conversation a pane shows: its current one, else the latest it ran.
    pub(super) fn pane_session(&self, terminal: &str) -> Option<&AgentSession> {
        let facts = self.facts();
        facts
            .current_agent(&self.workspace, terminal)
            .or_else(|| facts.latest(&self.workspace, terminal))
    }

    /// The CLI's mark and name do not require an associated conversation. A newly
    /// recognized process takes precedence over the pane's historical conversation.
    pub(super) fn pane_agent(&self, terminal: &str) -> Option<Agent> {
        self.facts().pane_agent(
            &self.workspace,
            &self.store.recognition().terminal_agents,
            terminal,
        )
    }

    /// The current sessions of these terminals, in workspace order.
    pub(super) fn current_on(&self, terminals: &[String]) -> Vec<&AgentSession> {
        self.facts().current_on(&self.workspace, terminals)
    }

    /// Every session that needs you: the one count the title row, the chip and the status
    /// bar all show. Only Fibo's own terminals ask; scanned-only sessions stay in the
    /// overview.
    pub(super) fn needs_you(&self) -> Vec<&AgentSession> {
        self.facts().needs_you(&self.workspace)
    }

    /// Which Agent each pane holds, for its tint. One the host sees but cannot read (a
    /// shared-daemon Codex, a Claude that saves no transcript) still counts: the host says
    /// which Agent is behind each terminal note.
    pub(super) fn mark_pane_agents(&mut self, cx: &mut Context<Self>) {
        for (id, pane) in &self.layout.panes {
            let agent = self
                .current_agent(id)
                .map(|s| s.runtime)
                .or_else(|| self.store.recognition().terminal_agents.get(id).copied());
            // What its conversation was asked, for pinning the turn's ask.
            let asks: Vec<String> = self
                .pane_session(id)
                .and_then(|s| self.workspace.content.get(&s.id))
                .map(|c| c.asks.iter().map(|q| q.text.clone()).collect())
                .unwrap_or_default();
            pane.update(cx, |p, cx| {
                p.agent = agent;
                p.set_asks(asks, cx);
            });
        }
    }

    /// Two sessions whose terminal is gone, as after closing their panes.
    #[cfg(feature = "visual-test")]
    pub(super) fn visual_close_two_sessions(&mut self) {
        for s in self.workspace.agent_sessions.iter_mut().take(2) {
            s.terminal = Some("closed-visual".into());
        }
    }
}

#[cfg(test)]
#[path = "frame_facts_tests.rs"]
mod tests;
