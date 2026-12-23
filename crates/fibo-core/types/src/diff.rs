//! Changes in one working tree, as a full diff or a summary.
use serde::{Deserialize, Serialize};

/// The reply to `diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diff {
    /// The work tree's top.
    pub cwd: String,
    /// Empty on a detached HEAD.
    pub branch: String,
    pub files: Vec<DiffFile>,
    pub added: u32,
    pub removed: u32,
    /// Some patches were cut or left out: the whole is over 512 KiB.
    pub truncated: bool,
    /// With `terminal`: the test and check commands its conversation last ran.
    #[serde(default)]
    pub checks: Vec<Check>,
    /// Only names and counts, from what the current turn's log says it changed: the reply a
    /// role without `dirs` gets, since git runs what a work tree's own config says (#125).
    /// No `patch`, no `branch`; `cwd` is the terminal's folder.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub summary: bool,
    /// The files are what the conversation's current turn changed, from its log, and this is
    /// when that turn began (0: not known). Absent: the work tree against HEAD, or a summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_began: Option<u64>,
}

/// A test or check command as the log recorded it: its exit code, never the Agent's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub command: String,
    /// What its output counted (`8 passed`); empty when it counted nothing readable.
    #[serde(default)]
    pub counts: String,
    pub ok: bool,
    pub at: u64,
    /// The conversation changed files after it ran, so it does not cover them.
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffFile {
    pub path: String,
    pub added: u32,
    pub removed: u32,
    /// `M`, `A`, `D`, `R` or `?` (untracked).
    pub status: String,
    /// Unified diff, at most 64 KiB; empty for a binary file.
    pub patch: String,
    pub truncated: bool,
    /// What the reader should know of this file beside its patch, in words: only counts are
    /// known, it has changed since, it is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}
