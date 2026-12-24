//! The replies about what a terminal's screen asks of its user.
use serde::{Deserialize, Serialize};

/// The reply to `ask`: what an approval asks about, read on the machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ask {
    /// Issued for the exact prompt and CLI execution returned by a scoped read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    /// The question on screen, as a card's `approval` has it.
    pub question: String,
    /// The title as the CLI writes it: `Bash command`, `Edit file`.
    pub kind: String,
    /// The whole command, the file, the tool and its arguments. Empty when the screen's
    /// layout is not one the machine knows: nothing is guessed.
    pub subject: String,
    /// What the CLI says it does.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// A file's new contents or a diff, as the prompt shows them.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// The subject ran off the top of what the machine could read: there is more of it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// What the menu's 「don't ask again」 option grants, in the person's words; its scope
    /// differs by menu. None: the menu has no such option, and `always` would be refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub always: Option<String>,
}

/// An Agent asking whether to update itself before it does anything (Codex's
/// 「Update available」).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAsk {
    /// Its words: the versions from and to.
    pub question: String,
}

/// An Agent asking to have changed hooks reviewed before it does anything (Codex's 「Hooks
/// need review」). A phone can only go on without them: what they run is on the computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HooksAsk {
    /// Its words: how many are new or changed.
    pub question: String,
}

/// An Agent asking to be trusted with a folder before it does anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustAsk {
    /// Its words.
    pub question: String,
    /// The folder as its screen writes it; `trust` names it back.
    pub folder: String,
}
