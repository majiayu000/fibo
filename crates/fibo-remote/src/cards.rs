//! The replies of `cards` and `modes`.
use crate::protocol::{Card, Machine, Other, Space};
pub use fibo_core_types::{AgentControls, ContinueAfter, WaitKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The reply to `modes`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModeOptions {
    pub options: Vec<ModeOption>,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModeOption {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub current: bool,
    /// After this it runs commands without asking; needs `allow_full`.
    #[serde(default)]
    pub full: bool,
}

/// The reply to `cards`: [`List`] as what changed since the `rev` asked about. An absent field
/// has not changed; all of them absent, nothing has.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Cards {
    /// What to send as `since` next, on this connection only.
    pub rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<Machine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spaces: Option<Vec<Space>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet: Option<Vec<Space>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todos: Option<Vec<Todo>>,
    /// [`List::warnings`]. Empty when they are over; absent from hosts before 12-24 too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warnings: Option<Vec<String>>,
    /// Every running terminal in order, when the set or its order changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<String>>,
    /// The cards that differ, whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<Card>,
    /// The sessions of [`List::others`](crate::protocol::List) in order, when the set changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub others_order: Option<Vec<String>>,
    /// The ones that differ, whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others_changed: Vec<Other>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub others_more: Option<usize>,
}

/// A todo you have not closed. Hosts before 11-08 sent only those no conversation worked
/// on yet, with only the first four fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Todo {
    #[serde(default)]
    pub agent_name: String,
    pub id: String,
    pub space: String,
    pub title: String,
    pub agent: String,
    /// `status::TaskState::key`, and its words (`label`).
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub state_label: Option<String>,
    /// The exact workspace outcome to echo as `seen` in `todooutcome`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_seen: Option<Value>,
    /// The host's version of that particular decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_version: Option<String>,
    /// What you wrote when you noted it.
    #[serde(default)]
    pub said: String,
    #[serde(default)]
    pub acceptance: Vec<String>,
    /// Progress written back, oldest first.
    #[serde(default)]
    pub notes: Vec<TodoNote>,
    #[serde(default)]
    pub created: Option<u64>,
    /// The open terminal of a conversation working on it, to go to instead of starting one.
    /// One that needs you comes before the others.
    #[serde(default)]
    pub terminal: Option<String>,
    /// With no such terminal, one its CLI runs in the background: a page to open instead of
    /// starting a second Agent on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The day to look at it again, `YYYY-MM-DD` as stored, and how the window says it
    /// (`已到期 3 天`). This and the rest are absent from hosts before 12-24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_label: Option<String>,
    /// Past its day, or on it, by the calendar of the machine that holds it: a phone's own
    /// may be in another time zone.
    #[serde(default)]
    pub overdue: bool,
    #[serde(default)]
    pub due_today: bool,
    /// How many of its conversations need you, as its card on the board counts them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<u32>,
    /// That count in the card's own words (`1 个要你处理`); none when nothing does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TodoNote {
    pub at: u64,
    pub text: String,
}
