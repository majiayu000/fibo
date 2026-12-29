//! The reply to `search`: saved messages holding some words, newest first.
use crate::protocol::Speaker;
use serde::{Deserialize, Serialize};

/// Most characters `query` may have; more is refused rather than cut.
pub const LONGEST_QUERY: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub matches: Vec<Match>,
    /// Older matches exist: ask again with it as `before`. Its content is the machine's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Match {
    /// The conversation it was said in, and what that is called now.
    pub session: String,
    pub title: String,
    /// The terminal it still runs in; absent once it does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<String>,
    pub space: String,
    pub cwd: String,
    /// As a card's `agent` and `agent_name`.
    pub agent: String,
    pub agent_name: String,
    /// Seconds since the epoch.
    pub at: u64,
    pub role: Speaker,
    /// The words around the match, secrets hidden.
    pub text: String,
    /// Non-overlapping [start, end) offsets in the displayed text, in UTF-16 code units.
    #[serde(default)]
    pub highlights: Vec<[usize; 2]>,
}
