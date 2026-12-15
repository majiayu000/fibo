//! Which group a session's state puts it in, decided once for every surface: the board's
//! columns (this machine's cards, other machines' and the phone's, which read the
//! `column` their host computed), and the sidebar's buckets and row tiers.
use crate::model::{AgentSession, Outcome, Workspace};
use crate::sidebar::Bucket;
use crate::status::{self, Status};

/// The board's columns, left to right in the order work moves; what waits on you or
/// failed has its own column, 要你处理 (decided 11-02).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Column {
    Todo,
    Running,
    Needs,
    Review,
    Done,
    Stale,
}
impl Column {
    pub const ALL: [Self; 6] = [
        Self::Todo,
        Self::Running,
        Self::Needs,
        Self::Review,
        Self::Done,
        Self::Stale,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Todo => crate::t!("待办"),
            Self::Running => Status::Running.label(),
            Self::Needs => status::needs_you_word(),
            // Stopped and put off ones; finished turns are in 要你处理 since 11-03.
            Self::Review => Status::Paused.label(),
            Self::Done => Status::Closed.label(),
            Self::Stale => Status::Stale.label(),
        }
    }
    /// The name in the remote protocol's `Card::column` and in element ids.
    pub fn key(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Running => "running",
            Self::Needs => "needs",
            Self::Review => "review",
            Self::Done => "done",
            Self::Stale => "stale",
        }
    }
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }
    /// Whether a card here is work not yet wrapped up, what every 「N 个没收尾」 counts
    /// (#520): 在跑, 要你处理 and 停下了, a closed tab's too. 做完了 is wrapped up;
    /// 很久没动 has its own count beside the board's heading and the sidebar stops
    /// counting it.
    pub fn unfinished(self) -> bool {
        matches!(self, Self::Running | Self::Needs | Self::Review)
    }
}

/// How long a conversation you marked done stays in 做完了.
const DONE_FOR: u64 = 86_400;

/// Which column an open or just-finished session belongs in; `None` keeps it off the board.
pub fn column(w: &Workspace, s: &AgentSession, now: u64) -> Option<Column> {
    if w.session_quiet(s) {
        return None;
    }
    match status::of(w, s, now) {
        // Just opened, no turn yet, or put off until later: nothing to put on a card.
        Status::Fresh | Status::Deferred => None,
        Status::Closed => (s.outcome == Outcome::Completed
            && completed_within(w, &s.id, now, DONE_FOR))
        .then_some(Column::Done),
        // 等后台 too: a monitor or a wakeup brings it back (12-03).
        g if g.moving() => Some(Column::Running),
        // The one count of 要你处理 (status::needs_you): the chip, the sidebar and this
        // column agree. A finished or failed one whose tab you closed waits in 停下了.
        _ if w.needs_you(s, now) => Some(Column::Needs),
        // A live Waiting prompt whose session or todo you already closed/deferred does not
        // ask for you and must not fall into 停下了.
        Status::Waiting if !s.outcome.needs_review(now) || status::task_closed(w, s) => {
            (s.outcome == Outcome::Completed && completed_within(w, &s.id, now, DONE_FOR))
                .then_some(Column::Done)
        }
        Status::Stale => Some(Column::Stale),
        // 停下了 is for work the workbench was following. A scanned log can tell us
        // how a turn ended, but by itself it is only a conversation to find in history.
        _ if s.managed()
            || s.task.is_some()
            || s.outcome != Outcome::Open
            || w.outcome_history.last(&s.id).is_some()
            || w.background_job(s).is_some() =>
        {
            Some(Column::Review)
        }
        _ => None,
    }
}
/// Not hidden as automation: a conversation with an interactive record, or one a hook
/// bound before its first prompt wrote anything.
pub fn shown(w: &Workspace, s: &AgentSession) -> bool {
    match w.content.get(&s.id) {
        Some(c) => c.hidden_for(s).is_none(),
        None => s.current && s.binding.is_some(),
    }
}

/// The one count of 没收尾 (#520): the board's heading and its list page, the status
/// bar, the sidebar's foot and the ⌘P palette's counts all ask this, so they say the same
/// number. A session on the board in a column that is not wrapped up
/// (`Column::unfinished`), in a space not put aside and not hidden as automation; whether
/// its tab is still open does not matter.
pub fn unfinished(w: &Workspace, s: &AgentSession, now: u64) -> bool {
    unfinished_column(w, s, now).is_some()
}

/// The board column an unfinished session is in (`unfinished`), for counts split by column.
pub fn unfinished_column(w: &Workspace, s: &AgentSession, now: u64) -> Option<Column> {
    if !shown(w, s) {
        return None;
    }
    column(w, s, now).filter(|c| c.unfinished())
}

fn completed_within(w: &Workspace, id: &str, now: u64, window: u64) -> bool {
    w.outcome_history
        .last(id)
        .is_some_and(|h| h.after == Outcome::Completed && now.saturating_sub(h.at) < window)
}

/// The sidebar group a state falls in. 要你处理 holds every stopped turn that is yours
/// (11-03): asking, failed, finished for you to check or cut off (12-15); the sidebar narrows it to what
/// `status::needs_you` counts. 在跑 holds what goes on by itself, 等后台 included (12-03).
pub fn bucket(g: Status) -> Bucket {
    match g {
        _ if g.needs_you() => Bucket::Attention,
        _ if g.moving() => Bucket::Running,
        Status::Fresh => Bucket::Fresh,
        Status::Stale => Bucket::Stale,
        // Marked complete or put off: no longer moving on its own.
        _ => Bucket::Stopped,
    }
}

/// What needs you, in this order: waiting on you, failed, a finished turn, a cut-off one.
const NEEDS_ORDER: [Status; 4] = [
    Status::Waiting,
    Status::Error,
    Status::Review,
    Status::Paused,
];
/// Where a state stands inside 要你处理 (`NEEDS_ORDER`): what blocks the Agent before a
/// finished turn to check. One that is not there goes last.
pub fn needs_order(g: Status) -> usize {
    NEEDS_ORDER
        .iter()
        .position(|o| *o == g)
        .unwrap_or(NEEDS_ORDER.len())
}
/// Sidebar row tiers by the shown state: what needs you (`attention`, in `NEEDS_ORDER`),
/// then live work, then the rest, then sessions opened but not yet spoken to, then what
/// has gone quiet. Inside a tier the newest comes first.
pub fn rank(g: Status, attention: bool) -> (u8, usize) {
    if attention {
        return (0, needs_order(g));
    }
    match bucket(g) {
        Bucket::Running => (1, 0),
        Bucket::Fresh => (3, 0),
        Bucket::Stale => (4, 0),
        _ => (2, 0),
    }
}
