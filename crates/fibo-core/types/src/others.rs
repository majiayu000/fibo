//! What a phone's list holds beside running terminals: conversations with none of their own
//! ([`Other`]), and an Agent a terminal was opened to start that has no conversation ([`Launch`]).
use crate::cards::Phase;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OtherKind {
    /// It ran in a Fibo terminal; its Agent or that terminal is gone.
    Ended,
    /// Its CLI runs it outside any terminal, a resume away (Claude's background jobs).
    Background,
    /// It runs in another terminal program. Its log is all the computer has.
    External,
}

/// A conversation the computer lists that has no running terminal. Named by `session`: there is
/// no terminal to type into or read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Other {
    pub session: String,
    pub kind: OtherKind,
    pub title: String,
    pub agent: String,
    #[serde(default)]
    pub agent_name: String,
    pub space: String,
    pub cwd: String,
    /// `Status::phase`, `Status::key` and its word, as a card has them.
    pub phase: Phase,
    pub status: String,
    pub status_label: String,
    /// Counted in 要你处理, as the desktop counts it.
    #[serde(default)]
    pub needs_you: bool,
    /// The current turn came back from snooze, as on a terminal card.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reminder_due: bool,
    /// What it asks, what it does, or how it ended and what it stopped on, in the host's words.
    #[serde(default)]
    pub detail: String,
    /// When it last changed, Unix seconds.
    pub updated: u64,
    /// `open` with `resume` picks this very conversation up (a background one is attached to).
    #[serde(default)]
    pub resumable: bool,
    /// What `outcome` needs. Absent where settling it is not offered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_seen: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_version: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LaunchState {
    Starting,
    /// Started a while ago and still nothing of it is seen.
    Late,
    /// Its command ended with an error before any conversation.
    Failed,
    /// Its command ended without one, before any conversation.
    Exited,
}

/// The Agent a terminal was opened to start, while no conversation there is known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launch {
    pub state: LaunchState,
    pub agent: String,
    pub agent_name: String,
    /// A row's state word, and the whole sentence.
    pub label: String,
    pub line: String,
    /// The first message it was handed: the task, if it never read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// The conversation it was to pick back up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}
