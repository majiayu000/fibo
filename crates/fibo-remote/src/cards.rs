//! The replies of `cards` and `modes`.
use crate::protocol::{Card, Machine, Space};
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
    /// Every running terminal in order, when the set or its order changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<String>>,
    /// The cards that differ, whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<Card>,
}

/// Machine-readable category of a `Card::waiting` prompt so clients never have to
/// regex-match localized host text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitKind {
    /// Only the computer's browser can finish this (e.g. MCP browser handoff).
    Browser,
    /// Only the computer can fill this form (e.g. MCP form elicitation).
    Form,
    /// Free-form text prompt: whatever the user types is the reply.
    FreeInput,
    /// Numbered choices presented on screen (`1. …`, `2. …`).
    Choices,
    /// Interactive terminal menu / dialog whose options aren't parsed into buttons.
    Menu,
    /// Claude's menu to start on a plan: `2` starts and asks before each edit, `1` starts in
    /// auto mode, `3` takes words on what to change. Phones from before it read it as `Menu`.
    Plan,
}

/// Capabilities of the actual host adapter; old hosts leave them absent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentControls {
    pub steer: bool,
    pub send_now: bool,
    pub effort: bool,
    #[serde(default)]
    pub suggestion: bool,
    pub busy_input: Option<String>,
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
    #[serde(default)]
    pub terminal: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TodoNote {
    pub at: u64,
    pub text: String,
}
