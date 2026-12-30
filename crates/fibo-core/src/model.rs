pub use crate::agent::Agent;
pub use crate::layout::{Axis, Layout};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Workspace {
    pub revision: u64,
    #[serde(default)]
    pub last_left: u64,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub outcome_history: History,
    #[serde(default)]
    pub outcome_versions: OutcomeVersions,
    #[serde(default)]
    pub task_outcomes: std::collections::HashMap<String, Outcome>,
    /// When each todo was written down and closed, and the progress written back.
    #[serde(default)]
    pub task_logs: std::collections::HashMap<String, TaskLog>,
    /// One proven binding consumes this override; None cancels the tab default.
    #[serde(default)]
    pub pending_tasks: std::collections::HashMap<String, Option<String>>,
    /// Terminals a restarted host lost, with the conversation each was running then
    /// (None: only its shell). Terminals lost before this was kept have no entry.
    #[serde(default)]
    pub lost_agents: std::collections::HashMap<String, Option<String>>,
    /// How each conversation's Agent was last started in a Fibo terminal: the flags a
    /// resume repeats (model, permissions, config), never a prompt or an old resume.
    #[serde(default)]
    pub agent_launch: std::collections::HashMap<String, Vec<String>>,
    /// Session -> opaque identity of the observed CLI binding. Only present on
    /// live snapshots. A restart or a rebind requires a new observation.
    #[serde(default)]
    pub agent_runs: std::collections::HashMap<String, RunStamp>,
    /// Terminal -> what the host started its Agent with, until it first runs a conversation.
    #[serde(default)]
    pub agent_starts: std::collections::HashMap<String, AgentStart>,
    /// Conversations a CLI runs outside any terminal (Claude Code's daemon: `claude --bg`,
    /// `/fork`). Only live ones: the host keeps it from what each CLI reports.
    #[serde(default)]
    pub background_jobs: Vec<BackgroundJob>,
    /// Spaces you put aside (先不管): everything in them stays and keeps running, and none
    /// of it asks for you until you take the space back.
    #[serde(default)]
    pub quiet_spaces: std::collections::BTreeSet<String>,
    /// Where each space's terminals last were when one was closed. A new tab in a space
    /// with no folder of its own starts there; a folder set on the space always wins.
    #[serde(default)]
    pub space_last_cwd: std::collections::BTreeMap<String, String>,
    /// Terminals whose session sits in the sidebar's 置顶, in the order pinned. Kept by the
    /// host so every window that looks at this machine sees the same pins. None: a host
    /// from before it kept them, whose windows keep pins in `<config>/sidebar` instead.
    #[serde(default)]
    pub pinned_terminals: Option<Vec<String>>,
    /// Conversation -> the turn (`Content::turn_key`) someone last looked at, in any
    /// window on any machine (`model/seen_turns.rs`).
    #[serde(default)]
    pub seen_turns: std::collections::BTreeMap<String, String>,
    /// What the host does later on its own because the user ticked it (`model/scheduled.rs`).
    /// None: a host that does none of it, whose windows do not offer it.
    #[serde(default, deserialize_with = "scheduled::read_schedule")]
    pub scheduled: Option<Schedule>,
    /// Due day -> Unix time of 9:00 on the host that will open the session.
    /// Only in client snapshots. The stored task log keeps the calendar day alone.
    #[serde(default)]
    pub due_start_times: std::collections::BTreeMap<String, u64>,
    /// The steps todos are cut into (`model/task_steps.rs`). None: a host from before them.
    #[serde(default, deserialize_with = "task_steps::read_steps")]
    pub task_steps: Option<TaskSteps>,
    /// What belongs to 总管 as a position (`model/manager_desk.rs`). None: a host from before
    /// it, which replaces one 总管 by another at once.
    #[serde(default)]
    pub manager_desk: Option<ManagerDesk>,
    /// A manually linked branch session ID and its parent session ID.
    #[serde(default)]
    pub review_branches: std::collections::BTreeMap<String, String>,
    pub spaces: Vec<Space>,
    pub tasks: Vec<Task>,
    pub tabs: Vec<Tab>,
    pub terminals: Vec<Terminal>,
    /// Shared row by row between copies of the workspace; see `SharedRow`.
    pub agent_sessions: Vec<SharedRow<AgentSession>>,
    pub content: ContentMap,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub notifications: bool,
    /// A short sound when a session starts waiting on you or fails, with or without
    /// the system notification. Off until chosen, so an upgrade stays quiet.
    #[serde(default)]
    pub sound: bool,
    pub stale_days: u32,
    pub away_minutes: u32,
    pub default_agent: Agent,
    /// Keep the host's computer from sleeping by itself while something waits for the user
    /// or is soon due (`crate::awake`). Off until chosen.
    #[serde(default)]
    pub keep_awake: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            notifications: false,
            sound: false,
            stale_days: 3,
            away_minutes: 30,
            default_agent: Agent::default(),
            keep_awake: false,
        }
    }
}
/// The deepest space whose folder holds `cwd` and lies inside `within`'s folder, when
/// there is one deeper than `within` itself: a terminal opened in a broad space (say
/// ~/code) at a project that has its own space belongs to that project's space. A
/// space without a folder, or a `cwd` outside `within`, keeps `within`.
pub fn narrower_space<'a>(spaces: &'a [Space], within: &str, cwd: &str) -> Option<&'a Space> {
    let outer = spaces.iter().find(|s| s.id == within)?;
    if outer.cwd.is_empty() {
        return None;
    }
    let cwd = std::path::Path::new(cwd);
    spaces
        .iter()
        .filter(|s| s.cwd.len() > outer.cwd.len())
        .filter(|s| std::path::Path::new(&s.cwd).starts_with(&outer.cwd) && cwd.starts_with(&s.cwd))
        .max_by_key(|s| s.cwd.len())
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    pub id: String,
    pub name: String,
    pub cwd: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub space: String,
    pub title: String,
    pub description: String,
    pub acceptance: Vec<AcceptanceCriterion>,
    pub agent: Agent,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptanceCriterion {
    pub id: String,
    pub description: String,
    /// Session records attached to this criterion, oldest first. Never an Agent's claim
    /// or an automatic acceptance flag; a failed test stays here as an attempt.
    #[serde(default, deserialize_with = "criterion_evidence")]
    pub evidence: Vec<CriterionEvidence>,
}
/// Older clients and scripts sent one source string or null here; both mean none.
fn criterion_evidence<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<CriterionEvidence>, D::Error> {
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::Array(items) => serde_json::from_value(serde_json::Value::Array(items))
            .map_err(serde::de::Error::custom),
        _ => Ok(vec![]),
    }
}
/// A copy of one session record: a session keeps only its latest few, and the criterion
/// must keep what proved it after the session moves on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CriterionEvidence {
    pub session: String,
    pub record: crate::content::Evidence,
}
impl AcceptanceCriterion {
    /// Whether a successful test, commit or file change backs it.
    pub fn proven(&self) -> bool {
        self.evidence.iter().any(|e| e.record.proves())
    }
}
/// Criteria with the same text as an earlier one fold into it, evidence included; empty
/// ones are dropped. The order of first appearance stays.
pub fn merge_criteria(criteria: Vec<AcceptanceCriterion>) -> Vec<AcceptanceCriterion> {
    let mut merged: Vec<AcceptanceCriterion> = Vec::new();
    for mut c in criteria {
        c.description = c.description.trim().to_owned();
        if c.description.is_empty() {
            continue;
        }
        match merged.iter_mut().find(|m| m.description == c.description) {
            Some(first) => {
                for e in c.evidence {
                    if !first.evidence.contains(&e) {
                        first.evidence.push(e);
                    }
                }
            }
            None => merged.push(c),
        }
    }
    merged
}

impl Task {
    /// What goes into the Agent's own input box. Never a shell argument; blank parts
    /// leave no empty headings behind.
    pub fn prompt(&self) -> String {
        let mut parts = vec![self.title.trim().to_owned()];
        if !self.description.trim().is_empty() {
            parts.push(self.description.trim().to_owned());
        }
        let criteria: Vec<_> = self
            .acceptance
            .iter()
            .map(|c| c.description.trim())
            .filter(|c| !c.is_empty())
            .map(|c| format!("- {c}"))
            .collect();
        if !criteria.is_empty() {
            parts.push(t!("验收标准：\n{list}", list = criteria.join("\n")));
        }
        parts.join("\n\n")
    }
    /// How many criteria have evidence that proves them.
    pub fn proven(&self) -> usize {
        self.acceptance.iter().filter(|c| c.proven()).count()
    }
}
pub use fibo_platform::shell::quote_posix as shell_quote;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub id: String,
    pub space: String,
    /// A creation default, never the ownership of existing agent sessions.
    pub default_task: Option<String>,
    pub title: String,
    pub layout: Option<Layout>,
}

/// Side tabs `fibo split`/`run` opens are `side~<terminal>`, then `~2`, `~3`.
pub const SIDE_TAB: &str = "side~";
impl Tab {
    /// A side tab's title is the default it was opened with (「Codex 的旁屏」), never a
    /// name someone gave: it stays on the tab and is not handed to a conversation.
    pub fn is_side(&self) -> bool {
        self.id.starts_with(SIDE_TAB)
    }
}

/// A managed PTY. Its shell may run many distinct agent conversations over time.
/// Placement belongs exclusively to Tab.layout; PTY identity survives closing its view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Terminal {
    pub id: String,
    pub space: String,
    pub argv: Vec<String>,
    /// Where it started, then wherever its shell last said it went (OSC 7).
    pub cwd: String,
    pub pid: Option<u32>,
    pub state: ProcessState,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
}

/// CLI identity is (runtime, cli_session_id), independent of PTY and placement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSession {
    pub id: String,
    pub runtime: Agent,
    pub cli_session_id: String,
    /// Last associated terminal; retained for historical conversations.
    pub terminal: Option<String>,
    /// At most one current conversation per terminal. This is not its outcome.
    pub current: bool,
    pub task: Option<String>,
    pub outcome: Outcome,
    pub updated: u64,
    pub cwd: String,
    pub transcript: String,
    /// What the user called it; empty leaves the name to the CLI and the first ask.
    #[serde(default)]
    pub name: String,
    /// The evidence that tied it to its terminal; `None` while it has never been bound.
    #[serde(default)]
    pub binding: Option<Binding>,
}
/// How a conversation was tied to the terminal running it, strongest first. Each CLI
/// offers some of these; the host tries every one it offers and refuses ambiguity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Binding {
    /// The process names its conversation: on its command line (`--session-id`, `resume`)
    /// or in its CLI's own registry of live sessions.
    Process,
    /// The CLI's own hook reported its conversation from inside the terminal.
    Hook,
    /// The process holds the transcript open.
    OpenFile,
    /// What went into the TUI, not anything its process or files say: the newest prompt
    /// shows on exactly one screen or was submitted there, or the host started this
    /// terminal's Agent with the conversation's first message or with this conversation
    /// to resume. Any of these may move to another thread of the same TUI later.
    Screen,
    /// The conversation this terminal ran went on in this session, run by the CLI outside
    /// the terminal (Claude Code's background daemon); the terminal only shows it.
    Continued,
}
impl Binding {
    pub fn label(self) -> &'static str {
        match self {
            Self::Process => t!("进程报出的会话 ID"),
            Self::Hook => t!("Agent 的 Hook 上报"),
            Self::OpenFile => t!("进程打开的对话文件"),
            Self::Screen => t!("画面上的提示词，或打开它时给它的任务、对话"),
            Self::Continued => t!("日志写明从这个终端的会话接着跑"),
        }
    }
}
/// Where a conversation's name comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameSource {
    User,
    Task,
    /// The CLI's own: Codex's generated thread name, Claude's `/rename`, desktop or
    /// generated title, Grok's summary.
    Agent,
    FirstAsk,
}
impl NameSource {
    pub fn label(self, agent: Agent) -> String {
        match self {
            Self::User => t!("你起的名").into(),
            Self::Task => t!("待办标题").into(),
            Self::Agent => t!("{name} 起的名", name = agent.name()),
            Self::FirstAsk => t!("第一句话").into(),
        }
    }
}
impl AgentSession {
    /// Started in a Fibo terminal. Conversations found only by scanning CLI logs
    /// never ask for attention; they stay visible in the overview.
    pub fn managed(&self) -> bool {
        self.terminal.is_some()
    }
}

/// A conversation its CLI runs outside any terminal, and the id that CLI's attach command
/// takes (`AgentSpec::attach`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BackgroundJob {
    pub runtime: Agent,
    pub cli_session_id: String,
    pub id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProcessState {
    Starting,
    Running,
    Draining,
    Exited,
    Interrupted,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    #[default]
    Open,
    Completed,
    Deferred {
        reason: String,
        until: u64,
    },
    Abandoned,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutcomeChange {
    pub session: String,
    pub before: Outcome,
    pub after: Outcome,
    pub at: u64,
    pub reason: String,
}
impl Outcome {
    /// An abandoned conversation has its own label once its live work has ended.
    pub fn session_status_label(&self, status: crate::status::Status) -> &'static str {
        if *self == Self::Abandoned && status == crate::status::Status::Closed {
            t!("已放弃")
        } else {
            status.label()
        }
    }

    /// Done or given up: you have decided, and nothing waits for a time to come.
    pub fn settled(&self) -> bool {
        matches!(self, Self::Completed | Self::Abandoned)
    }

    pub fn needs_review(&self, now: u64) -> bool {
        matches!(self, Self::Open) || matches!(self, Self::Deferred { until, .. } if *until <= now)
    }
}

impl Workspace {
    /// The operation keeps this exact target from the moment the user selects it.
    pub fn agent_run(&self, terminal: &str) -> Option<AgentRun> {
        self.session_run(self.current_agent(terminal)?)
    }

    /// The pane has already found the session for this frame.
    pub fn session_run(&self, session: &AgentSession) -> Option<AgentRun> {
        if !session.current {
            return None;
        }
        Some(AgentRun {
            terminal: session.terminal.clone()?,
            session: session.id.clone(),
            token: self.agent_runs.get(&session.id)?.token.clone(),
        })
    }

    /// User input invalidates a close, but leaves the process target intact.
    pub fn review_input(&self, session: &str) -> Option<u64> {
        self.agent_runs.get(session)?.input
    }

    /// One desktop event per visible wait, failure or finished turn. The window
    /// and the host compare the same key before showing or claiming a notice.
    pub fn desktop_event(
        &self,
        session: &AgentSession,
        at: u64,
    ) -> Option<(String, crate::status::Status, &crate::content::Content)> {
        use crate::{
            hook::Event,
            status::{self, Status},
        };
        // 总管 is in no list and no count, but what it asks or says is for you all the same.
        let yours = self.needs_you(session, at)
            || status::asks_for_you(self, session, at) && self.is_manager(session);
        if !session.managed() || !yours {
            return None;
        }
        let content = self.content.get(&session.id)?;
        let state = status::of(self, session, at);
        let event = match state {
            Status::Waiting => Event::Waiting,
            Status::Error => Event::Error,
            Status::Review => Event::Done,
            _ => return None,
        };
        Some((content.event_key(event), state, content))
    }

    /// The outcome and turn this copy shows for a session.
    pub fn seen_session(&self, session: &AgentSession) -> SeenSession {
        SeenSession {
            outcome: session.outcome.clone(),
            turn: self.current_turn(&session.id).unwrap_or_default().into(),
        }
    }

    /// Fills an outcome edit's `seen` from this copy, the one its sender is looking at.
    pub fn stamp(&self, edit: &mut Edit) {
        match edit {
            Edit::SetOutcome { id, seen, .. } if seen.is_none() => {
                *seen = self
                    .agent_sessions
                    .iter()
                    .find(|s| &s.id == id)
                    .map(|s| self.seen_session(s));
            }
            Edit::SetTaskOutcome { id, seen, .. } if seen.is_none() => {
                *seen = Some(
                    self.task_outcomes
                        .get(id.as_str())
                        .cloned()
                        .unwrap_or_default(),
                );
            }
            _ => {}
        }
    }
    pub fn review_since(&self, id: &str) -> u64 {
        self.outcome_history.last_review(id).unwrap_or(0)
    }
    pub fn next_deadline(&self, now: u64) -> Option<u64> {
        let mut times = Vec::new();
        for session in &self.agent_sessions {
            if let Outcome::Deferred { until, .. } = session.outcome {
                times.push(until);
            }
            if let Some(c) = self.content.get(&session.id) {
                if c.hidden_for(session).is_some()
                    || !session.outcome.needs_review(now)
                    || crate::status::task_closed(self, session)
                {
                    continue;
                }
                if c.turn == crate::content::Turn::Running && session.terminal.is_none() {
                    times.push(
                        c.updated
                            .saturating_add(crate::status::EXTERNAL_RUNNING_TTL_SECS),
                    );
                }
                if c.turn != crate::content::Turn::Running
                    || crate::status::live_terminal(self, session).is_none()
                {
                    let last_turn = if c.turn_started > 0 {
                        c.turn_started
                    } else {
                        c.updated
                    };
                    let since = match session.outcome {
                        Outcome::Deferred { until, .. } => last_turn.max(until),
                        _ => last_turn.max(self.review_since(&session.id)),
                    };
                    times.push(
                        since.saturating_add(u64::from(self.settings.stale_days) * 86400 + 1),
                    );
                }
            }
        }
        for outcome in self.task_outcomes.values() {
            if let Outcome::Deferred { until, .. } = outcome {
                times.push(*until);
            }
        }
        times.into_iter().filter(|t| *t > now).min()
    }

    /// The tab name of a terminal as every surface outside the window shows it (the
    /// CLI, the phone, plugins): `tab_title` without the titles programs set, which
    /// only the window reads. Empty when the terminal sits in no tab.
    pub fn terminal_tab_title(&self, terminal: &str) -> String {
        self.terminal_tab(terminal)
            .map(|tab| self.tab_title(tab, &std::collections::HashMap::new(), None))
            .unwrap_or_default()
    }
    pub fn tab_terminals(&self, id: &str) -> Vec<String> {
        self.tabs
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.layout.as_ref())
            .map(Layout::ids)
            .unwrap_or_default()
    }
    pub fn terminal_tab(&self, id: &str) -> Option<&Tab> {
        self.tabs
            .iter()
            .find(|t| t.layout.as_ref().is_some_and(|l| l.contains(id)))
    }
    /// What a conversation is called and where that name comes from, best first: the
    /// name the user gave it, the one its CLI keeps, its first ask, the task it was
    /// started for or given. `None` when none of those is known. Its own words come before
    /// the task's: the conversations of one task do different things, and the tab they
    /// share is the one called by the task. Two of one task called the same also say
    /// their Agent (`task_names`).
    pub fn session_naming(&self, s: &AgentSession) -> Option<(String, NameSource)> {
        let named = s.name.trim();
        if !named.is_empty() {
            return Some((named.to_owned(), NameSource::User));
        }
        let (name, source) = self.automatic_naming(s)?;
        let tail = self.distinct_tail(s, &name);
        Some((name + &tail, source))
    }
    /// `session_title` in two: its words, then what tells it from another conversation of
    /// its task (` · Codex`, empty when nothing does). A row too narrow for both shortens
    /// the words and keeps the tail whole. The two always join to `session_title`.
    pub fn session_title_parts(&self, s: &AgentSession) -> (String, String) {
        if s.name.trim().is_empty()
            && !self.is_manager(s)
            && let Some((name, _)) = self.automatic_naming(s)
        {
            let tail = self.distinct_tail(s, &name);
            return (name, tail);
        }
        (self.session_title(s), String::new())
    }
    /// The tab a running conversation has to itself: a name given to that tab names
    /// the conversation too, so the tab and the sidebar never disagree.
    pub fn sole_session_tab(&self, s: &AgentSession) -> Option<&Tab> {
        if !s.current {
            return None;
        }
        let tab = self.terminal_tab(s.terminal.as_deref()?)?;
        let ids = self.tab_terminals(&tab.id);
        let others = self.agent_sessions.iter().any(|o| {
            o.id != s.id && o.current && o.terminal.as_ref().is_some_and(|id| ids.contains(id))
        });
        (!others).then_some(tab)
    }
    /// Age labels and recency ordering use the same clock. After a turn finishes,
    /// transcript maintenance can advance the file time (even permanently in a
    /// saved session) without the agent doing any more work.
    pub fn session_updated(&self, s: &AgentSession) -> u64 {
        let Some(c) = self.content.get(&s.id) else {
            return s.updated;
        };
        use crate::content::Turn;
        if matches!(c.turn, Turn::Error | Turn::Interrupted)
            || c.turn == Turn::Completed
                && !c.background.is_some_and(|b| b.keeps_working() || b.wakes())
        {
            if c.signal_at > 0 && c.signal_at >= c.turn_started {
                return c.signal_at;
            }
            if c.updated > 0 && c.updated >= c.turn_started {
                return c.updated;
            }
        }
        c.updated.max(s.updated)
    }
    /// The folder a terminal works in as every surface names it: its conversation's
    /// when one is current there (an Agent started after a `cd` reports its own),
    /// else the one its shell last reported (or was started in).
    pub fn terminal_cwd(&self, terminal: &Terminal) -> String {
        self.current_agent(&terminal.id)
            .map(|s| s.cwd.clone())
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| terminal.cwd.clone())
    }
    /// See `status::needs_you`, the one count of 要你处理.
    pub fn needs_you(&self, s: &AgentSession, now: u64) -> bool {
        crate::status::needs_you(self, s, now)
    }
    pub fn session_name(&self, s: &AgentSession) -> Option<String> {
        self.session_naming(s).map(|(name, _)| name)
    }
    /// The name every surface shows: `session_name`, else the latest ask of a
    /// conversation read only from its tail, else its CLI and directory.
    pub fn session_title(&self, s: &AgentSession) -> String {
        // Named by what it is: its last ask is one of many things it looks after.
        if s.name.trim().is_empty() && self.is_manager(s) {
            return crate::t!("总管").into();
        }
        if let Some(name) = self.session_name(s) {
            return name;
        }
        self.content
            .get(&s.id)
            .and_then(|c| c.asks.last())
            .map(|q| crate::content::short(&crate::content::topic(&q.text), 70))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| {
                let dir = std::path::Path::new(&s.cwd)
                    .file_name()
                    .map_or(s.cwd.clone(), |n| n.to_string_lossy().into_owned());
                format!("{} · {dir}", s.runtime.executable())
            })
    }
    pub fn current_agent(&self, terminal: &str) -> Option<&AgentSession> {
        self.agent_sessions
            .iter()
            .find(|s| s.current && s.terminal.as_deref() == Some(terminal))
            .map(|s| &**s)
    }
    /// `current_agent` of every terminal at once, for one pass over the sessions.
    pub fn current_agents(&self) -> std::collections::HashMap<&str, &AgentSession> {
        let mut by_terminal = std::collections::HashMap::new();
        for s in self.agent_sessions.iter().filter(|s| s.current) {
            if let Some(terminal) = s.terminal.as_deref() {
                by_terminal.entry(terminal).or_insert(&**s);
            }
        }
        by_terminal
    }
    /// The command that resumes a conversation with the flags its Agent was started with.
    /// The id of the background job running `session` outside any terminal, if one is live.
    pub fn background_job(&self, session: &AgentSession) -> Option<&str> {
        (self.background_jobs.iter())
            .find(|j| j.runtime == session.runtime && j.cli_session_id == session.cli_session_id)
            .map(|j| j.id.as_str())
    }
    /// The command that shows `session` in a new terminal: attaching to its background job
    /// while one runs it (resuming would fork a second copy), else resuming it.
    pub fn resume_command(&self, session: &AgentSession) -> String {
        let attach = |job| session.runtime.attach_command(job);
        if let Some(command) = self.background_job(session).and_then(attach) {
            return command;
        }
        let launch = self
            .agent_launch
            .get(&session.id)
            .map_or(&[][..], Vec::as_slice);
        session
            .runtime
            .resume_command(&session.cli_session_id, launch)
    }
}

mod agent_start;
mod content_map;
mod history;
mod manager;
mod outcome_versions;
pub use agent_start::{AgentStart, EndedStart};
pub use content_map::ContentMap;
pub use history::History;
pub use manager::{MANAGER_RULES, MANAGER_SPACE, Manager};
mod manager_desk;
#[cfg(test)]
pub(crate) use manager_desk::tests::changing as manager_desk_changing;
pub use manager_desk::{AnswerAsk, HANDOVER_PATIENCE, Handover, HandoverStand, ManagerDesk};
pub use outcome_versions::OutcomeVersions;
mod edit;
pub use edit::{AgentRun, Edit, RunStamp, SeenSession, Setting, SpaceRemoval};
mod pins;
mod scheduled;
pub use scheduled::{Dropped, Hold, Schedule, Scheduled, Step, Work};
mod scheduled_start;
pub use scheduled_start::{ON_TIME, START_HOUR, TaskStart};
mod shared_row;
pub use shared_row::SharedRow;
mod seen_turns;
mod space;
mod task_due;
mod task_edit;
pub use task_due::{days_until, due_label, parse_due};
mod task_log;
pub use task_log::{NOTE_LIMIT, TaskLog, TaskNote, short_id};
mod tab_names;
mod tabs;
mod task_names;
mod task_steps;
pub use task_steps::{
    STEP_NAME_LIMIT, StepChange, StepMark, StepRef, StepSession, TaskStep, TaskSteps,
};
#[cfg(test)]
mod task_names_tests;
#[cfg(test)]
mod tests;
mod workspace_edit;

#[cfg(test)]
mod background_job_tests;
#[cfg(test)]
mod identity_tests;
#[cfg(test)]
mod side_tab_tests;
#[cfg(test)]
mod split_task_tests;
