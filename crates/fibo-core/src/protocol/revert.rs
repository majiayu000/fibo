//! The desktop's two confirmation flows use the same native protocol. No file
//! contents, backup paths or arbitrary working directories are accepted for writes.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    Git {
        terminal: String,
        /// What the panel saw. The host independently resolves the live terminal.
        root: String,
        path: String,
        review: String,
    },
    Turn {
        session: String,
        key: String,
        log: u64,
        record_digest: [u8; 32],
        /// Digest of the path-to-record offsets displayed in this panel.
        shown: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Preview(Target),
    Confirm(String),
    Undo(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    /// Issued for an actionable preview, then a different ticket for undo.
    pub ticket: Option<String>,
    pub files: Vec<Outcome>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    pub path: String,
    pub status: Status,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    Restore,
    Trash,
    Unchanged,
    Conflict,
    Staged,
    Unsupported,
    Restored,
    RestoredWithWarning(String),
    Trashed,
    Undone,
    UndoneWithWarning(String),
    Failed(String),
}

/// A marker describes the displayed change. It never authorizes writing a file.
pub fn review_id(value: &impl Serialize) -> String {
    let bytes = serde_json::to_vec(value).expect("a file review is plain JSON");
    format!("{:x}", Sha256::digest(bytes))
}
