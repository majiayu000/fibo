//! The one answer to "what is this session doing", for every surface: sidebar, panes,
//! tabs, status bar, board, overview, palette, menu bar, plugins, phones. Each state has
//! one key, one word and one glyph; the app gives it one color (specs/status-model).
//!
//! Where the reading came from (the screen, a hook, the log) is evidence, not a state:
//! a turn running in a Fibo terminal and one running in a log are both 在跑.
//! Whether you have looked yet is attention, not a state: an unseen finished turn is
//! still 等你验收.
use crate::content::{Content, Turn};
mod review;
mod said;
use crate::model::{AgentSession, Outcome, ProcessState, Task, Terminal, Workspace};
pub use review::*;
pub use said::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Waiting,
    Error,
    Running,
    /// The turn ended and only a server, a monitor or a scheduled wakeup it left is still
    /// alive. Grouped with 在跑, but the turn itself is idle until it wakes.
    Background,
    /// The turn ended; whether the work is done is yours to say (2026-11-02).
    Review,
    /// A live agent that has not started a turn yet: just opened, or `/clear`ed.
    Fresh,
    /// The turn was interrupted, or the agent is gone without finishing one.
    Paused,
    /// Untouched past the stale days.
    Stale,
    /// You put it off until a time that has not come yet.
    Deferred,
    /// You marked it complete (or abandoned it): the only 做完了.
    Closed,
}

impl Status {
    /// A review may produce a banner. Only a blocking event can ring on its own.
    pub fn desktop_enabled(self, settings: &crate::model::Settings) -> bool {
        settings.notifications || (settings.sound && self.blocked())
    }

    pub const ALL: [Self; 10] = [
        Self::Waiting,
        Self::Error,
        Self::Running,
        Self::Background,
        Self::Review,
        Self::Fresh,
        Self::Paused,
        Self::Stale,
        Self::Deferred,
        Self::Closed,
    ];
    /// The name in a theme file, the plugin protocol and logs.
    pub fn key(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Error => "error",
            Self::Running => "running",
            Self::Background => "background",
            Self::Review => "review",
            Self::Fresh => "fresh",
            Self::Paused => "paused",
            Self::Stale => "stale",
            Self::Deferred => "deferred",
            Self::Closed => "closed",
        }
    }
    /// The state named by [`Status::key`], e.g. from another machine's cards.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == key)
    }
    /// One word per state everywhere; nothing else spells these (tests/guard.rs).
    pub fn label(self) -> &'static str {
        match self {
            Self::Waiting => crate::t!("等你回答"),
            Self::Error => crate::t!("出错了"),
            Self::Running => crate::t!("在跑"),
            Self::Background => crate::t!("等后台"),
            Self::Review => crate::t!("等你验收"),
            Self::Fresh => crate::t!("新开的"),
            Self::Paused => crate::t!("停下了"),
            Self::Stale => crate::t!("很久没动"),
            Self::Deferred => crate::t!("稍后再看"),
            Self::Closed => crate::t!("做完了"),
        }
    }
    /// The word where only a few letters fit (the menu bar's count cards). The same as
    /// [`Status::label`] in Chinese; English drops "for you".
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Waiting => crate::t!("等你回答#short"),
            Self::Review => crate::t!("等你验收#short"),
            _ => self.label(),
        }
    }
    /// The terminal style's symbol. ✓ is yours to give; a turn waiting for it is the open
    /// diamond beside 等你回答's ◆.
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Waiting => "◆",
            Self::Error => "✕",
            Self::Running => "◐",
            Self::Background => "◔",
            Self::Review => "◇",
            Self::Fresh => "○",
            Self::Paused => "‖",
            Self::Stale => "·",
            Self::Deferred => "◷",
            Self::Closed => "✓",
        }
    }
    /// Stopped and yours (要你处理, 11-03 定不再分处理和验收): waiting on you, failed, a
    /// turn that ended for you to check, or one cut off mid-turn (Esc: 12-15, it fell under
    /// 已完成). Not 等后台: a monitor or a wakeup brings it back, so it sits with 在跑 (12-03).
    pub fn needs_you(self) -> bool {
        matches!(
            self,
            Self::Waiting | Self::Error | Self::Review | Self::Paused
        )
    }
    /// The Agent cannot go on without you: the urgent part of 要你处理, the only one that
    /// sounds and colors the 要你处理 chip orange or red (等你验收 gets a silent banner).
    pub fn blocked(self) -> bool {
        matches!(self, Self::Waiting | Self::Error)
    }
    /// Work in flight: a turn under way, what spins and takes the running color. 等后台 is
    /// not: its turn ended and only a monitor or a scheduled wakeup will bring it back.
    pub fn working(self) -> bool {
        matches!(self, Self::Running)
    }
    /// Goes on without you: a turn under way, or 等后台, which a monitor or a wakeup brings
    /// back. Where 在跑 is a group or a count (the sidebar, the board, the chips), this is
    /// what is in it; 等后台 keeps its own mark there (12-03).
    pub fn moving(self) -> bool {
        matches!(self, Self::Running | Self::Background)
    }
    /// A pane offers 标记完成 (its header button and its menu) whenever the Agent is not
    /// mid-turn or asking you and it is not settled yet: done is yours to say. 出错了 counts:
    /// a turn cut off by a usage limit is one you may call done (12-18), as are 新开的,
    /// 很久没动 and 稍后再看.
    pub fn offers_complete(self) -> bool {
        !matches!(self, Self::Running | Self::Waiting | Self::Closed)
    }
    /// The coarse phase scripts and the phone wait on: at work, asking you, or not
    /// moving (everything else, failed included).
    pub fn phase(self) -> Phase {
        match self {
            Self::Running => Phase::Working,
            Self::Waiting => Phase::Waiting,
            _ => Phase::Idle,
        }
    }
}

/// What a live Agent is doing at the coarsest grain, always taken from a `Status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    Working,
    Waiting,
    Idle,
}
impl Phase {
    /// The word `fibo list`, `fibo wait` and the phone protocol use.
    pub fn key(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Idle => "idle",
        }
    }
}

pub use crate::program_state::of_program;

/// When the turn behind 在跑 began, for 「在跑 · 12 分钟」; `None` in any other state.
pub fn running_since(w: &Workspace, s: &AgentSession, now: u64) -> Option<u64> {
    (of(w, s, now).moving())
        .then(|| w.content.get(&s.id)?.running_since())
        .flatten()
}

/// The last decision brought this turn back from snooze.
pub fn reminder_due(w: &Workspace, s: &AgentSession) -> bool {
    w.outcome_history.current_review(&s.id).is_some_and(|at| {
        w.content
            .get(&s.id)
            .is_none_or(|c| c.turn_started_at() <= at)
    })
}

/// The todos still to start, the board's 待办 on every surface: not put away or closed,
/// and no conversation works on them yet.
pub fn open_todos(w: &Workspace, now: u64) -> Vec<&Task> {
    let open = |t: &&Task| {
        w.task_outcomes
            .get(&t.id)
            .unwrap_or(&Outcome::Open)
            .needs_review(now)
            && !w
                .agent_sessions
                .iter()
                .any(|s| s.task.as_ref() == Some(&t.id))
            && !w.space_quiet(&t.space)
    };
    w.tasks.iter().filter(open).collect()
}

/// Every todo you have not closed, started or not: a todo outlives the sessions run for it.
/// Newest first, so what you just wrote is where you are looking; todos from before times
/// were kept, and those written in the same second, go by the order they were added.
pub fn unfinished_todos(w: &Workspace, now: u64) -> Vec<&Task> {
    let mut todos: Vec<&Task> = (w.tasks.iter().rev())
        .filter(|t| {
            (w.task_outcomes.get(&t.id))
                .unwrap_or(&Outcome::Open)
                .needs_review(now)
                && !w.space_quiet(&t.space)
        })
        .collect();
    todos.sort_by_key(|t| {
        std::cmp::Reverse(w.task_logs.get(&t.id).and_then(|l| l.created).unwrap_or(0))
    });
    todos
}

/// The running Fibo terminal whose current conversation this is.
pub fn live_terminal<'a>(w: &'a Workspace, s: &AgentSession) -> Option<&'a Terminal> {
    if !s.current {
        return None;
    }
    let id = s.terminal.as_ref()?;
    w.terminals
        .iter()
        .find(|t| &t.id == id && t.state == ProcessState::Running)
}

/// Cleanup only settles an outstanding conversation once its live work is gone.
pub fn can_cleanup_session(w: &Workspace, s: &AgentSession, now: u64) -> bool {
    s.outcome.needs_review(now) && live_terminal(w, s).is_none() && w.background_job(s).is_none()
}

/// No turn has started in this conversation: no record yet, or one with no ask and no
/// turn state. An empty Claude reads as this, not as 等你验收.
pub fn fresh(c: Option<&Content>) -> bool {
    c.is_none_or(|c| c.asks.is_empty() && c.turn == Turn::Unknown)
}

/// Where a todo stands. Its outcome is yours; the rest is read from its sessions and
/// its acceptance evidence. The only place a todo's state is decided: the todo detail,
/// the sidebar's todo rows and the board read this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    NotStarted,
    /// No session works for it, but an Agent wrote progress: not 未开始.
    Noted,
    /// An Agent's latest note says it is done; yours to confirm or send back.
    Claimed,
    /// Nothing moved on it for `TODO_IDLE_DAYS` and nothing works on it: folded away,
    /// still open.
    Idle,
    /// A session of it is still open.
    Working,
    /// Every session you started for it is marked done, and you have not closed it.
    Settled,
    /// Every acceptance criterion has evidence.
    Proven,
    Completed,
    Deferred,
    Abandoned,
}
impl TaskState {
    /// What a client keys its look on; `label` is what it shows.
    pub fn key(self) -> &'static str {
        match self {
            Self::NotStarted => "not_started",
            Self::Noted => "noted",
            Self::Claimed => "claimed",
            Self::Idle => "idle",
            Self::Working => "working",
            Self::Settled => "settled",
            Self::Proven => "proven",
            Self::Completed => "completed",
            Self::Deferred => "deferred",
            Self::Abandoned => "abandoned",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::NotStarted => crate::t!("未开始"),
            Self::Noted => crate::t!("有进展"),
            Self::Claimed => crate::t!("等你确认"),
            Self::Idle => crate::t!("搁着"),
            Self::Working => crate::t!("进行中"),
            Self::Settled => crate::t!("会话都做完了"),
            Self::Proven => crate::t!("验收齐了"),
            Self::Completed => crate::t!("已完成"),
            Self::Deferred => crate::t!("稍后再看"),
            Self::Abandoned => crate::t!("已放弃"),
        }
    }
    /// Closed by you: its sessions no longer ask for you and take no new conversation.
    pub fn closed(self) -> bool {
        matches!(self, Self::Completed | Self::Abandoned)
    }
    /// Out of the way in a list: closed, or 搁着. Folded, never hidden for good.
    pub fn folded(self) -> bool {
        self.closed() || self == Self::Idle
    }
    /// Where it goes in a list: yours to judge first, then work under way, then the rest.
    pub fn rank(self) -> u8 {
        match self {
            Self::Claimed => 0,
            Self::Proven => 1,
            Self::Settled => 2,
            Self::Working => 3,
            Self::Noted => 4,
            Self::NotStarted => 5,
            Self::Idle => 6,
            Self::Deferred => 7,
            Self::Completed => 8,
            Self::Abandoned => 9,
        }
    }
}
/// A todo nothing moved on for this long, with nothing working on it, reads 搁着.
pub const TODO_IDLE_DAYS: u64 = 14;

pub fn task_state(w: &Workspace, task: &Task, now: u64) -> TaskState {
    match w.task_outcomes.get(&task.id).unwrap_or(&Outcome::Open) {
        Outcome::Completed => return TaskState::Completed,
        Outcome::Abandoned => return TaskState::Abandoned,
        Outcome::Deferred { until, .. } if *until > now => return TaskState::Deferred,
        _ => (),
    }
    let log = w.task_logs.get(&task.id);
    let notes = log.map_or(&[][..], |l| l.notes.as_slice());
    if notes.last().is_some_and(|n| n.done) {
        return TaskState::Claimed;
    }
    if !task.acceptance.is_empty() && task.proven() == task.acceptance.len() {
        return TaskState::Proven;
    }
    if let Some(state) = crate::task_flow::state(w, task, now) {
        return state;
    }
    let sessions: Vec<&AgentSession> = (w.agent_sessions.iter())
        .map(|s| &**s)
        .filter(|s| s.task.as_ref() == Some(&task.id))
        .collect();
    if sessions.iter().any(|s| of(w, s, now) != Status::Closed) {
        return TaskState::Working;
    }
    // When it last moved. A todo written before `created` was kept, with no note and no
    // session, has no time at all: unknown is not old.
    let moved = (log.and_then(|l| l.created).into_iter())
        .chain(notes.iter().map(|n| n.at))
        .chain(w.steps(&task.id).iter().map(|s| s.at))
        .chain(sessions.iter().map(|s| w.session_updated(s)))
        .max();
    if moved.is_some_and(|at| now.saturating_sub(at) > TODO_IDLE_DAYS * 86400) {
        return TaskState::Idle;
    }
    let written = !notes.is_empty()
        || (w.steps(&task.id).iter()).any(|s| s.mark != crate::model::StepMark::Open);
    match (sessions.is_empty(), !written) {
        (false, _) => TaskState::Settled,
        (true, false) => TaskState::Noted,
        (true, true) => TaskState::NotStarted,
    }
}
/// How long an external log (no managed terminal) stays 在跑 without new output.
pub const EXTERNAL_RUNNING_TTL_SECS: u64 = 900;

/// The todo a session works for is one you closed.
pub fn task_closed(w: &Workspace, s: &AgentSession) -> bool {
    s.task.as_ref().is_some_and(|id| {
        matches!(
            w.task_outcomes.get(id),
            Some(Outcome::Completed | Outcome::Abandoned)
        )
    })
}

/// The name of the group `needs_you` counts (waiting on you, failed, or finished for you
/// to check), wherever it is shown: the window's chip and board column, the menu bar,
/// the sidebar's groups.
pub fn needs_you_word() -> &'static str {
    crate::t!("要你处理")
}

/// Whether a session asks for you now: stopped and yours (`Status::needs_you`), in a Fibo terminal
/// that is open in a tab (its process may have failed) or run by its CLI in the background,
/// not one you put off or closed
/// (nor its todo), and not hidden
/// as automation.
/// The one place 要你处理 is counted: the window's chip and board, the menu bar, the
/// phone and notifications all ask this.
pub fn needs_you(w: &Workspace, s: &AgentSession, now: u64) -> bool {
    asks_for_you(w, s, now) && !w.session_quiet(s)
}

/// `needs_you` without asking whether its space is put aside: what a 先不管 line counts as
/// waiting.
pub fn asks_for_you(w: &Workspace, s: &AgentSession, now: u64) -> bool {
    // The session's own fields first: the window asks this of every session on every
    // frame, and most fail here before the content lookup hashes their id.
    // The terminal's conversation, in a tab (one whose process failed still asks), or one
    // its CLI runs in the background, a click from a terminal.
    ((s.managed()
        && s.current
        && s.terminal
            .as_ref()
            .is_some_and(|t| w.terminal_tab(t).is_some()))
        || w.background_job(s).is_some())
        && s.outcome.needs_review(now)
        && crate::status_group::shown(w, s)
        && !task_closed(w, s)
        && of(w, s, now).needs_you()
}

/// A terminal whose Agent asks something before any conversation (to trust its folder, to
/// update itself: `RecognitionStatus::first_asks`) counts in 要你处理 by itself, when it is
/// in a tab, its space is not put aside, and no session there already counts: before the
/// answer there is no conversation to count. The phone's card says so too.
pub fn first_ask_needs_you(w: &Workspace, terminal: &str, now: u64) -> bool {
    first_ask_visible(w, terminal)
        && w.current_agent(terminal)
            .is_none_or(|s| !needs_you(w, s, now))
}

/// Whether a first prompt is visible, even when its conversation already counts.
pub fn first_ask_visible(w: &Workspace, terminal: &str) -> bool {
    w.terminal_tab(terminal).is_some() && !w.terminal_quiet(terminal)
}

/// The state of what runs in a terminal. An Agent asking something before any conversation
/// (`asks_first`: trust its folder, update itself) is waiting on you, with or without a
/// conversation: it does nothing until you answer. With
/// no conversation, a program that reports its own state (OSC 7501) has that one, as the
/// window's row shows it.
pub fn of_terminal(
    w: &Workspace,
    terminal: &str,
    asks_first: bool,
    report: Option<&crate::protocol::ProgramReport>,
    now: u64,
) -> Option<Status> {
    if asks_first {
        return Some(Status::Waiting);
    }
    match w.current_agent(terminal) {
        Some(s) => Some(of(w, s, now)),
        None => report.map(|r| of_program(&r.state)),
    }
}

/// The session's state now. The only place that decides it.
pub fn of(w: &Workspace, s: &AgentSession, now: u64) -> Status {
    decide(w, s, now).0
}

/// Which rule `of` took, for the host's log (docs/decisions/2026-12-16-logging.md): the
/// state and why come from one decision, so the log cannot name a rule `of` did not use.
pub fn why(w: &Workspace, s: &AgentSession, now: u64) -> (Status, &'static str) {
    decide(w, s, now)
}

fn decide(w: &Workspace, s: &AgentSession, now: u64) -> (Status, &'static str) {
    let content = w.content.get(&s.id);
    if live_terminal(w, s).is_some() || w.background_job(s).is_some() {
        live(w, s, (content).map(std::sync::Arc::as_ref), now)
    } else {
        recorded(w, s, (content).map(std::sync::Arc::as_ref), now)
    }
}

/// What you decided overrides what the agent last did, once its turn is over.
fn decided(w: &Workspace, s: &AgentSession, now: u64) -> Option<(Status, &'static str)> {
    // Closing a todo is your outcome for every session working on it.
    if task_closed(w, s) {
        return Some((Status::Closed, "its todo is closed"));
    }
    match s.outcome {
        Outcome::Completed | Outcome::Abandoned => Some((Status::Closed, "outcome decided")),
        Outcome::Deferred { until, .. } if until > now => Some((Status::Deferred, "put off")),
        _ => None,
    }
}

/// An agent in a Fibo terminal or a live background job: what it is doing right now wins.
fn live(w: &Workspace, s: &AgentSession, c: Option<&Content>, now: u64) -> (Status, &'static str) {
    let background = c.and_then(|c| c.background).unwrap_or_default();
    let turn = c.map_or(Turn::Unknown, |c| c.turn);
    match turn {
        Turn::Waiting => return (Status::Waiting, "live: turn waits"),
        Turn::Running => return (Status::Running, "live: turn runs"),
        // Its subagents, or a job it waits for, still work for it: the turn is not over.
        Turn::Completed if background.keeps_working() => {
            return (Status::Running, "live: background work keeps the turn");
        }
        _ => (),
    }
    if let Some(d) = decided(w, s, now) {
        return d;
    }
    if fresh(c) {
        return (Status::Fresh, "live: no turn yet");
    }
    match turn {
        Turn::Error => (Status::Error, "live: turn failed"),
        // Only what will wake it. A server wakes nothing, so that turn is simply over.
        Turn::Completed if background.wakes() => {
            (Status::Background, "live: background will wake it")
        }
        Turn::Interrupted => (Status::Paused, "live: turn interrupted"),
        _ => (Status::Review, "live: turn over"),
    }
}

/// Every other session: what its log and its terminal's exit say.
fn recorded(
    w: &Workspace,
    s: &AgentSession,
    c: Option<&Content>,
    now: u64,
) -> (Status, &'static str) {
    if let Some(d) = decided(w, s, now) {
        return d;
    }
    let default = Content {
        updated: s.updated,
        ..Default::default()
    };
    let c = c.unwrap_or(&default);
    // A recorded session with a terminal has already left it, or the terminal itself ended.
    // Recent output is only a fallback for external sessions without a managed process.
    let left_its_terminal = s.terminal.is_some();
    let running = c.turn == Turn::Running
        && !left_its_terminal
        && now.saturating_sub(c.updated) < EXTERNAL_RUNNING_TTL_SECS;
    let last_turn = if c.turn_started > 0 {
        c.turn_started
    } else {
        c.updated
    };
    let since = match s.outcome {
        Outcome::Deferred { until, .. } => last_turn.max(until),
        _ => last_turn.max(w.review_since(&s.id)),
    };
    if !running && now.saturating_sub(since) > u64::from(w.settings.stale_days) * 86400 {
        return (Status::Stale, "recorded: older than stale_days");
    }
    // A question in the log waits for you only while someone can answer it. A session
    // bound to a Fibo terminal reads its record here only once its agent has left
    // that terminal (or the terminal ended, or its row is gone): nobody is left to ask.
    if c.turn == Turn::Waiting && !left_its_terminal {
        return (Status::Waiting, "recorded: log waits");
    }
    // An exit with no code is 停下了: the host hung it up (its pane closed, `fibo close`)
    // or saw the end only by pid. Rows from before 12-10 kept a close's code: still 出错了.
    let failed = w
        .terminals
        .iter()
        .find(|t| s.terminal.as_ref() == Some(&t.id))
        .is_some_and(|t| {
            matches!(t.state, ProcessState::Failed | ProcessState::Interrupted)
                || t.exit_code.is_some_and(|c| c != 0)
        });
    if failed {
        (Status::Error, "recorded: its terminal failed")
    } else if c.turn == Turn::Error {
        (Status::Error, "recorded: log says the turn failed")
    } else if c.turn == Turn::Completed {
        (Status::Review, "recorded: log says the turn ended")
    } else if running {
        (Status::Running, "recorded: log ran lately")
    } else {
        (Status::Paused, "recorded: nothing running")
    }
}

#[cfg(test)]
#[path = "status_tests.rs"]
mod tests;
