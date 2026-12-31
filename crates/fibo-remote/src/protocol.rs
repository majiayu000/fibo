//! The JSON lines of the remote protocol, version [`VERSION`]: one object per line each
//! way, a line at most [`MAX_LINE`] bytes. A client sends [`Request`]s, `hello` first;
//! every line back is an [`Incoming`]. Unknown fields are ignored both ways, so either
//! side may add some without a new version.
use crate::role::Role;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const VERSION: u32 = 2;
pub const MAX_LINE: usize = 1 << 20;
pub use crate::asks::*;
pub use crate::cards::*;
pub use crate::chat::*;
pub use crate::files::*;
pub use crate::ops::{is_capability, is_rpc_op, Op, Request, CAPABILITIES, OPS};
pub use crate::pass_on::*;
pub use crate::search::*;
pub use crate::tools::*;
pub use crate::usage::*;
pub use fibo_core_types::{
    Card, Check, Diff, DiffFile, Launch, LaunchState, Other, OtherKind, Phase, Space,
};

/// A line from the machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Incoming {
    Stream(StreamMessage),
    /// `ok`'s shape depends on the op: [`Hello`], [`List`], [`Text`], [`Opened`], or `{}`.
    Reply {
        id: u64,
        ok: Value,
    },
    Failed {
        id: u64,
        error: String,
    },
    /// A line that could not be read as a request.
    Error {
        error: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamMessage {
    /// The id of the request that opened the stream.
    pub stream: u64,
    #[serde(flatten)]
    pub body: StreamBody,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum StreamBody {
    Event {
        event: Event,
    },
    /// The whole screen: base64 escape sequences that rebuild it, cursor, modes and
    /// alternate screen included, in a fresh emulator. Sent again after falling behind.
    Screen {
        cols: u16,
        rows: u16,
        vt: String,
    },
    /// Output after the screen, base64; feed it on.
    Output {
        vt: String,
    },
    /// Another client changed the size.
    Resized {
        cols: u16,
        rows: u16,
    },
    Exited {
        #[serde(default)]
        code: Option<i32>,
    },
    End {
        reason: String,
    },
}

/// One change, as `fibo events --json` prints it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// started, waiting, error, done, approval, approval_gone, answerable (the question or
    /// plan it waits on can now be answered: `cards` again), terminal_started, terminal_exited, session_switched (a terminal now shows another conversation:
    /// `session` is it, `detail` the one before), command_done, command_failed, or
    /// lagged (events were lost: `list` again).
    pub event: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<String>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Machine {
    #[serde(default)]
    pub agent_names: std::collections::BTreeMap<String, String>,
    /// Stays the same across restarts.
    pub id: String,
    pub name: String,
}

/// What `agents` answers: every Agent the machine knows, in the order its window offers them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentChoices {
    pub agents: Vec<AgentChoice>,
    /// The `id` the machine's own new tasks start with.
    pub default: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentChoice {
    /// As `open` and `lastsession` take it.
    pub id: String,
    pub name: String,
    /// None: the machine could not ask its login shell.
    pub installed: Option<bool>,
    /// `open` can hand it a first message; without one a phone has no use for starting it.
    pub message: bool,
    /// `open` can hand it pictures.
    pub images: bool,
    /// `lastsession` can find its conversations.
    pub last: bool,
    /// Picking one back up can carry a message.
    pub last_message: bool,
    /// What `open` can start it with (`openmodel`), in the CLI's own order; empty when the
    /// machine cannot tell, and then it starts with its own default.
    #[serde(default)]
    pub models: Vec<ModelChoice>,
    /// What it starts with when none is named: a `key` in `models`, or as its settings write
    /// one that is not there.
    #[serde(default)]
    pub default_model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelChoice {
    /// As `open` takes it.
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub detail: String,
    /// What `open` takes as `effort` with it.
    #[serde(default)]
    pub efforts: Vec<String>,
    /// The CLI's menu keeps it behind 「More models」.
    #[serde(default)]
    pub older: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub version: u32,
    pub machine: Machine,
    /// The ops this client may use.
    pub ops: Vec<String>,
    pub role: Role,
    /// `send`, `keys` and `answer` may carry a `request` id, unique within the `client`
    /// named in `hello`: sent again after a lost reply, it runs once and gets the first
    /// reply back, for a day. Absent from machines before 11-04.
    #[serde(default)]
    pub requests: bool,
    /// `macos` or `linux`; absent from machines before v2.
    #[serde(default)]
    pub os: Option<String>,
    /// The Fibo build answering, e.g. `0.1.0`; `version` above is the protocol's.
    #[serde(default)]
    pub app_version: Option<String>,
    /// Every relay the machine is on; a phone dials them all. Absent before 11-26.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relays: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_migration: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct List {
    pub machine: Machine,
    pub spaces: Vec<Space>,
    /// Spaces put aside (先不管): their conversations stay off the phone, the space itself is
    /// named so a phone can take it back (`spacequiet`). Absent from hosts before 11-09.
    #[serde(default)]
    pub quiet: Vec<Space>,
    pub terminals: Vec<Card>,
    /// What the board's 待办 holds; absent from hosts before 11-05.
    #[serde(default)]
    pub todos: Vec<Todo>,
    /// Conversations with no running terminal: ended, in the background, in another terminal
    /// program. Absent from hosts before 12-24.
    #[serde(default)]
    pub others: Vec<Other>,
    /// How many more ended ones there are, older than `others` goes back.
    #[serde(default)]
    pub others_more: usize,
    /// What the window's warning strips say of this machine's background program, a line
    /// each: with one, the states here may be old. Absent from hosts before 12-24.
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Text {
    pub text: String,
}

/// The reply to `chat`.

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileLines {
    pub path: String,
    pub added: u32,
    pub removed: u32,
}

/// The reply to `dirs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dirs {
    /// The folder listed; empty for a `query`.
    pub path: String,
    /// Its parent; absent at `/` and for a `query`.
    #[serde(default)]
    pub parent: Option<String>,
    pub home: String,
    pub dirs: Vec<Dir>,
    /// Terminal directories in use now, most recent first.
    pub recent: Vec<String>,
    /// A `query` ran out of its second of walking: there may be more.
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dir {
    pub name: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<GitInfo>,
    /// Live Agent conversations whose terminal is in it.
    pub sessions: u32,
    /// A terminal works in it or below it now.
    pub recent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitInfo {
    pub branch: String,
    /// Changed and untracked files; absent when counting took too long (a huge tree).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<u32>,
    /// A linked work tree, not the main checkout.
    pub worktree: bool,
}

/// The reply to `lastsession`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Last {
    /// Absent when this directory has no such conversation.
    #[serde(default)]
    pub session: Option<LastSession>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastSession {
    pub id: String,
    pub title: String,
    pub updated: u64,
    /// The terminal it still runs in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Speaker {
    User,
    Agent,
}

/// The reply to `send`. `draft` is there only when nothing was typed: the words found unsent
/// in the terminal's input box, redacted and cut short. Its request id is still unused.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    /// The complete draft and running CLI this preview belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_instance: Option<String>,
}

/// The reply to `events` and `watch`: the stream is open.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Opened {
    pub stream: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
