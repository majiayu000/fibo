use serde::{Deserialize, Serialize};

/// The host checks the conversation and approval screen before paste and submit.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TurnInput {
    pub session: Option<String>,
    pub id: String,
    pub text: String,
    pub steer: bool,
}

/// An image message is one write, including its attachment checks and final key.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PictureInput {
    pub id: String,
    pub session: Option<String>,
    pub images: Vec<String>,
    pub text: String,
    pub submit: bool,
    /// Some(false) queues it; Some(true) steers; None uses ordinary Enter.
    pub steer: Option<bool>,
}

/// The session and turn the client saw. An empty turn names a session before its first turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlTarget {
    pub session: String,
    pub turn: String,
}

impl ControlTarget {
    /// A receipt can identify the previous approval even when its first
    /// turn key arrived late. Answering still requires the exact target.
    pub fn can_check_next_approval(&self, current: &Self) -> bool {
        self == current || (self.turn.is_empty() && self.session == current.session)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AgentControl {
    /// Both the key and its confirmation name the execution that owns the turn.
    Interrupt {
        run: String,
    },
    AwaitInterrupt {
        run: String,
    },
    SendNow,
    ModeOptions(crate::modes::ModeKind),
    SetMode {
        kind: crate::modes::ModeKind,
        choice: String,
        allow_full: bool,
    },
    /// A whole message for this turn: Enter when it is idle, the Agent's queue key while it
    /// works. Hosts before it refuse it rather than send it to whatever turn is there.
    Say {
        text: String,
        /// The terminal's input count on a card that waits for review: goes in only while
        /// that turn still waits and nothing else was typed there. None also queues.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        idle_input: Option<u64>,
    },
}

/// The prompt and scope a remote client saw before answering it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ApprovalAnswer {
    pub id: String,
    pub target: Option<ControlTarget>,
    pub question: String,
    pub subject: Option<String>,
    pub detail: Option<String>,
    pub always_label: Option<String>,
    pub allow: bool,
    pub always: bool,
}

/// Before a conversation, the live terminal and its displayed prompt are the target.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FirstAnswer {
    Trust {
        folder: String,
        trust: bool,
    },
    Update {
        update: bool,
    },
    /// Starts without the hooks nobody has reviewed. Trusting them is not offered here: they
    /// run outside the sandbox, and this answer comes from where they cannot be read.
    SkipHooks,
}

/// An Agent asking to be trusted with a folder before it does anything.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustPrompt {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instance: String,
    pub agent: crate::agent::Agent,
    /// Its words.
    pub question: String,
    /// The folder as its screen writes it.
    pub folder: String,
}

/// An Agent asking, before any conversation, whether to update itself first (Codex's
/// 「Update available」). It waits there until you choose.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePrompt {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instance: String,
    pub agent: crate::agent::Agent,
    /// Its words: the versions from and to.
    pub question: String,
}
impl UpdatePrompt {
    /// Its line in the window and on the phone's card.
    pub fn note(&self) -> String {
        t!(
            "{agent} · {state} · 要不要更新 {name}",
            agent = self.agent.executable(),
            state = crate::status::Status::Waiting.label(),
            name = self.agent.name()
        )
    }
}

/// An Agent asking, before any conversation, to have changed hooks reviewed (Codex's 「Hooks
/// need review」, after a plugin update). Every new conversation stops there until they are.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HooksPrompt {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instance: String,
    pub agent: crate::agent::Agent,
    /// Its words: how many are new or changed.
    pub question: String,
}
impl HooksPrompt {
    /// Its line in the window and on the phone's card.
    pub fn note(&self) -> String {
        t!(
            "{agent} · {state} · 有 hook 要审",
            agent = self.agent.executable(),
            state = crate::status::Status::Waiting.label()
        )
    }
}
