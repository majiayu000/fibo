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
pub use crate::ops::{is_capability, is_rpc_op, Op, Request, CAPABILITIES, OPS};
pub use crate::tools::*;
pub use crate::usage::*;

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
    /// started, waiting, error, done, approval, approval_gone, terminal_started,
    /// terminal_exited, session_switched (a terminal now shows another conversation:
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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Space {
    pub id: String,
    pub name: String,
    pub cwd: String,
}

/// A running terminal and what its Agent is doing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Card {
    #[serde(default)]
    pub agent_name: String,
    #[serde(default)]
    pub controls: Option<crate::cards::AgentControls>,
    pub id: String,
    pub space: String,
    pub tab: String,
    pub cwd: String,
    pub phase: Phase,
    pub agent: Option<String>,
    pub session: Option<String>,
    pub title: Option<String>,
    /// The approval it asks, when it asks one.
    pub approval: Option<String>,
    /// What it waits on the user for.
    pub waiting: Option<String>,
    /// Machine-readable category of `waiting`, derived from the canonical untranslated
    /// wait reason so clients never need to regex-match localized host wording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_kind: Option<crate::cards::WaitKind>,
    /// The state the desktop shows (`Status::key`: waiting, error, running, review…)
    /// and its word; absent from hosts before 11-03 and for shells.
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub status_label: Option<String>,
    /// Waiting on you or failed, as the desktop counts 要你处理.
    #[serde(default)]
    pub needs_you: bool,
    /// It asks to be trusted with its folder before anything else; answer with `trust`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<TrustAsk>,
    /// It asks whether to update itself before anything else; answer with `update`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<UpdateAsk>,
    /// The board column the host put it in (`status_group::Column::key`: needs,
    /// running, review, done, stale); absent for shells, for conversations off the
    /// board, and from hosts before 11-05.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// An Agent runs here but no conversation is tied to it (e.g. a Codex on the shared
    /// daemon): `agent` says which, this says so in the user's words. Phase stays `shell`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The conversation’s current turn, for settlement and Agent controls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<String>,
    /// How the conversation was settled: open, done, deferred or abandoned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    /// The host expired a snooze on the turn still awaiting review.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reminder_due: bool,
    /// The exact workspace outcome to echo as `seen` in `outcome`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_seen: Option<Value>,
    /// The host's version of that particular decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_version: Option<String>,
    /// When the conversation last changed, in Unix seconds, so a board can mix its card
    /// with the desktop's own in time order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<u64>,
    /// The branch checked out in `cwd`; a detached HEAD gives its short commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// When the turn began, in Unix seconds, while the state is running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_since: Option<u64>,
    /// While running, what the log says it does now (`运行 cargo test`, `改 chat.tsx`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
    /// Host-rendered workflow summaries; one line per run, no phone-side parsing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workflows: Vec<String>,
    /// The model that last answered, as the log names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Its permission mode as its log last said it, in words to show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<String>,
    /// Semantic flag from the CLI; None means it has not been read.
    #[serde(default)]
    pub permission_full: Option<bool>,
    /// The subagents its sidebar row lists; none from hosts before 11-18.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<crate::subagent::Subagent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Working,
    Waiting,
    Idle,
    /// No Agent conversation: a shell or another program.
    Shell,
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
