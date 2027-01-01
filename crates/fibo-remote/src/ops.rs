//! The ops a machine may list in `hello`, plus their typed wire representations.
//!
//! `image` keeps a picture for a later `send`; `steer` says `send` takes `how` (`queue` or
//! `steer`, see the host's `turn_input`); `effort` says `modes` and `setmode` take the kind
//! `effort`; `spacequiet` puts a space aside or takes it back, and `list` names the ones put
//! aside in `quiet`. `sendnow` sends what the Agent has queued without waiting for the step
//! at hand; `toolslast` says `toolcalls` takes `last`; `agentcontrol` says stop, sendnow and
//! mode requests carry the displayed session and turn. `approvalscope` says `answer` checks
//! the displayed session and turn. `openimages` says `open` takes `images`, pictures for the
//! new Agent's first message. `openworktree` says a named `open` can start in a new Git
//! worktree. `openmodel` says `open` takes `model` and `effort`, out of what `agents` lists.
//! `file` reads a Markdown or plain-text file in a terminal's
//! folder, for a chat's file link. `transcribe` turns a phone's recording into text on the
//! computer; listed only where it can. `turndiff` says `diff` takes `turn`: what the
//! conversation changed this turn. `filemedia` says `file` also reads source files and answers
//! pictures as base64. `agents` lists what a new task can start; without it a
//! phone offers Claude Code and Codex. `continueafter` ticks a card's `continue_after`.
//! `pushreminder` says a 稍后提醒 that runs out rings an enrolled phone, whatever it chose for
//! finished turns; a phone promises that ring only when this is listed.
//! `passon` and `passonstart` hand a card with `pass_on` to another Agent; `search` finds words
//! in the messages the machine has saved.
//! `senddraft` says `send` takes `draft`. A held reply may identify the draft to confirm.
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub mod push;

/// Every entry `hello.ops` may advertise (RPC ops plus capability flags), in order.
pub const OPS: &[&str] = &[
    "hello",
    "list",
    "cards",
    "read",
    "send",
    "keys",
    "input",
    "answer",
    "approvalscope",
    "push",
    "pushdisable",
    "pushopen",
    "pushanswer",
    "ask",
    "trust",
    "update",
    "hooks",
    "chat",
    "events",
    "watch",
    "resize",
    "open",
    "end",
    "outcome",
    "close",
    "ping",
    "relaylearned",
    "diff",
    "turndiff",
    "dirs",
    "mkdir",
    "stop",
    "quota",
    "lastsession",
    "addspace",
    "usage",
    "toolcalls",
    "toolcall",
    "backfill",
    "todoadd",
    "todooutcome",
    "suggestion",
    "modes",
    "setmode",
    "image",
    "steer",
    "effort",
    "spacequiet",
    "sendnow",
    "agentcontrol",
    "toolslast",
    "openimages",
    "openworktree",
    "openmodel",
    "file",
    "filemedia",
    "transcribe",
    "agents",
    "continueafter",
    "pushreminder",
    "passon",
    "passonstart",
    "search",
    "senddraft",
];

/// Capability markers advertised inside `hello.ops` for older-client feature detection;
/// these are not callable RPC operations.
pub const CAPABILITIES: &[&str] = &[
    // A paired Noise session may stop its own alerts even without a delivery relay.
    "pushdisable",
    "approvalscope",
    "steer",
    "effort",
    "agentcontrol",
    "toolslast",
    "openimages",
    "openworktree",
    "openmodel",
    "pushreminder",
    "turndiff",
    "filemedia",
    "senddraft",
];

/// Returns true when `name` is a feature-detection capability flag rather than an RPC op.
pub fn is_capability(name: &str) -> bool {
    CAPABILITIES.contains(&name)
}

/// Returns true when `name` is a callable RPC operation listed in [`OPS`].
pub fn is_rpc_op(name: &str) -> bool {
    OPS.contains(&name) && !is_capability(name)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    #[serde(flatten)]
    pub op: Op,
}

/// An older bridge expects a string or an array respectively. An observed
/// request cannot pass through one with its target accidentally stripped.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ApprovalQuestion {
    Unscoped(String),
    Observed { text: String, instance: String },
}

/// A scoped phone reply must not be accepted as a bare boolean by an older bridge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FirstChoice {
    Direct(bool),
    Observed { accept: bool, instance: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum KeyInput {
    Manual(Vec<String>),
    /// A text answer has no key. A bridge supporting keys alone must reject it.
    Answer {
        session: String,
        turn: String,
        instance: String,
        answer: String,
    },
    Menu {
        session: String,
        turn: String,
        instance: String,
        key: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Op {
    /// Enabled carries every enrollment field. Disabled takes no token or device ID.
    Push {
        enabled: bool,
        #[serde(flatten)]
        enrollment: Option<push::Enrollment>,
    },
    PushOpen {
        notice: String,
        action: push::Action,
    },
    PushAnswer {
        claim: String,
        request: String,
        terminal: String,
        session: String,
        turn: String,
        question: String,
        subject: String,
        detail: String,
        path: String,
    },
    Hello {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<u32>,
        /// Names this client for the `request` ids its writes carry; stays the same
        /// across its reconnects (a device id). Without it, `request` is ignored.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client: Option<String>,
    },
    /// Replies [`crate::protocol::List`].
    List,
    /// What `list` says, sent as what changed since this connection's `since`:
    /// [`crate::cards::Cards`]. Without `since`, or with one this connection did not just
    /// give, all of it.
    Cards {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<u64>,
    },
    /// The last `lines` (default 50, at most 2000) of a screen as plain text:
    /// [`crate::protocol::Text`].
    Read {
        terminal: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<u64>,
    },
    /// Pastes `text`; `enter` then presses Enter.
    Send {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        terminal: String,
        text: String,
        #[serde(default)]
        enter: bool,
        /// `queue` or `steer` when the Agent is busy (advertised by `steer`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        how: Option<String>,
        /// See [`crate::protocol::Hello::requests`]; on `keys` and `answer` too.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
        /// Paths `image` answered, each pasted on its own before `text`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<String>,
        /// `ask` holds a message when unsent words stand in the terminal's input box.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draft: Option<String>,
        /// Keep `draft: ask` and echo this from [`crate::protocol::Sent`] only
        /// when the user chose to submit that draft along with the message.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draft_instance: Option<String>,
    },
    /// Paired phones may name a replayable write only for an observed menu key.
    /// Manual keys are immediate terminal input: `enter` `esc` `tab` `shift-tab` `backspace`
    /// `space` `up` `down` `left` `right` `home` `end` `page-up` `page-down` `delete`,
    /// `ctrl-a`…`ctrl-z`, or any single character.
    Keys {
        terminal: String,
        keys: KeyInput,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// Raw keyboard input, as a terminal emulator encodes it (base64): another desktop
    /// typing into this terminal. At most 64 KiB once decoded. Not offered to paired phones.
    Input {
        terminal: String,
        data: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// Answers the approval asking `question`; refused if it is no longer on screen.
    /// `always` takes the menu's 「don't ask again」 option, refused when it has none: never
    /// a plain allow in its place. `subject`, `detail` and `always_label` are what the client
    /// showed ([`crate::asks::Ask`]): refused if the screen now asks or offers something else.
    /// Paired phones need the displayed `session` and `turn` (empty before its first turn).
    Answer {
        terminal: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn: Option<String>,
        question: ApprovalQuestion,
        allow: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        always: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subject: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        always_label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// Answers a card's [`crate::asks::UpdateAsk`]: update now, or skip this time. The
    /// machine checks the menu is still there before pressing its key.
    Update {
        terminal: String,
        update: FirstChoice,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// Answers a card's [`crate::asks::HooksAsk`]. Only `false`, starting without them, is
    /// taken: trusting hooks is done on the machine, where what they run can be read.
    Hooks {
        terminal: String,
        hooks: FirstChoice,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// Answers a card's [`crate::asks::TrustAsk`]; the machine reads the screen around each
    /// key.
    Trust {
        terminal: String,
        folder: String,
        trust: FirstChoice,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// What the approval on a terminal's screen asks about: [`crate::asks::Ask`]. An error
    /// when it shows none.
    Ask {
        terminal: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn: Option<String>,
    },
    /// A conversation as chat: [`crate::chat::Chat`]. Names the `terminal` running it (its
    /// current conversation) or the `session`. Without `after` or `before`, the newest
    /// `limit` (default 50, at most 500); `after` gives those newer than a `seq`, `before`
    /// older.
    Chat {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        terminal: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u64>,
        /// Each Agent message also carries [`crate::tools::Tools`]: the tool calls since the
        /// message before it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        tools: bool,
    },
    /// Opens a stream of [`crate::protocol::StreamBody::Event`]s, the current state first.
    Events,
    /// Opens a stream of one terminal's screen: [`crate::protocol::StreamBody::Screen`], then
    /// output. `take`: as its writer, as a pane there would take it over; that machine's own
    /// panes turn read only until one takes it back. Then `resize` sizes it.
    Watch {
        terminal: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        take: bool,
    },
    /// A shell in a new tab of `space` (else the todo's, the one holding `cwd`, the first), in
    /// `cwd`: `{terminal, tab, space}` (older hosts: no `space`). With `agent` (`claude`…) the
    /// shell runs that Agent, `prompt` its first message; the shell stays once it exits.
    Open {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        space: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
        /// Starts the Agent for an existing todo id, in its space.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task: Option<String>,
        /// Paths `image` answered for the new Agent's first message (`openimages`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<String>,
        /// Picks a conversation back up (`lastsession` names it), in its Agent and its own
        /// directory, as the window does; `agent` and `cwd` are not read. If it still runs,
        /// the reply names that terminal with `existing` and nothing opens.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume: Option<String>,
        /// Starts a new conversation in its own worktree in the selected space.
        /// A pending response is checked again with the same request id.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        worktree: bool,
        /// What a new conversation starts with, as `agents` lists them (`openmodel`); without
        /// them the CLI's own default. Refused with `resume`, which keeps what it had.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// The conversation last worked on in `cwd` with `agent`, for 「接着上次的对话」:
    /// [`crate::protocol::Last`].
    LastSession {
        cwd: String,
        agent: String,
    },
    /// Makes a folder a space: [`crate::protocol::Space`]. One that already is keeps its
    /// space.
    AddSpace {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// Tokens each Agent's local logs say it used since `since` (Unix seconds, the phone's
    /// midnight): [`crate::usage::Usage`].
    Usage {
        since: u64,
    },
    /// Closes a terminal and stops what runs in it.
    End {
        terminal: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// Sets a conversation's exact outcome using the card's observed outcome and turn.
    Outcome {
        session: String,
        #[serde(rename = "next_outcome")]
        outcome: Value,
        seen: Value,
        version: String,
        /// An empty string is what a card without a turn observed.
        turn: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// Sizes the terminal a taken `watch` stream shows.
    Resize {
        stream: u64,
        cols: u16,
        rows: u16,
    },
    Close {
        stream: u64,
    },
    /// Answered `{}` at once: a client's heartbeat, to find a link that died quietly.
    Ping,
    /// The phone persisted the routes sent in its `hello` response.
    RelayLearned {
        migration: String,
    },
    /// What changed in a git work tree against HEAD, untracked files included:
    /// [`crate::protocol::Diff`]. Names the `terminal` whose directory it is, or the `cwd`.
    /// Read only. A role without `dirs` names a `terminal` only and gets
    /// [`crate::protocol::Diff::summary`]. `turn`, with a `terminal`: what its conversation
    /// changed this turn instead, from the log, so committed and outside Git too; only for a
    /// role that is given patches, to the others it changes nothing.
    Diff {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        terminal: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        turn: bool,
    },
    /// The folders in `path` (default home, `~` expands), or those under home whose name
    /// holds `query`: [`crate::protocol::Dirs`].
    Dirs {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        query: Option<String>,
    },
    /// Makes one folder in an existing one: `{path}`.
    Mkdir {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// Interrupts the Agent's turn, as the desktop's 中断 does; refused unless it runs.
    Stop {
        terminal: String,
        session: String,
        /// A distinct name keeps a bridge that only checks "turn" from dropping "run".
        running_turn: String,
        run: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// Sends the messages already queued for this Agent, scoped to its current turn.
    SendNow {
        terminal: String,
        session: String,
        turn: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// What the Agent in a terminal offers as your next prompt: [`crate::chat::Suggestion`].
    Suggestion {
        terminal: String,
    },
    /// What the terminal's Agent offers as `kind` (`model`, `permission` or `effort`) and
    /// which is on: [`crate::cards::ModeOptions`]. The machine opens the CLI's own menu to
    /// read it, so an error says when it cannot: the Agent is busy, asking something, or no
    /// CLI it knows.
    Modes {
        terminal: String,
        session: String,
        turn: String,
        kind: String,
    },
    /// Picks an option's `key`; replies `{model, permission}`, what the CLI then shows. An
    /// option marked `full` needs `allow_full`: the client has asked the person, and this is
    /// the only way to it.
    SetMode {
        terminal: String,
        session: String,
        turn: String,
        kind: String,
        choice: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        allow_full: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// The account limits each Agent last reported, within a week: [`crate::usage::Quotas`].
    Quota,
    /// Reads the next stretch of a conversation's log its first read skipped (names its
    /// `terminal` or `session`): [`crate::chat::Backfilled`]. Then `chat` with `before` has
    /// the messages.
    Backfill {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        terminal: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
    },
    /// The tool calls of one stretch of a conversation (names its `terminal` or `session`):
    /// [`crate::tools::ToolCalls`]. `seq` is the Agent message they led to (none: since the
    /// last message); `after` is the `next` of the page before; `limit` defaults to 100, at
    /// most 200.
    ToolCalls {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        terminal: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seq: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u64>,
        /// Only the stretch's last this many calls, oldest first (with `toolslast`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last: Option<u64>,
        /// With no `seq`: the stretch that ended at the turn's last 停下, which no reply folds
        /// (a host before 2026-11-27 ignores it and answers the empty stretch after it).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stopped: bool,
    },
    /// One call in full, from its raw log lines, secrets hidden:
    /// [`crate::tools::ToolCallDetail`], the head and tail of its input and output. With
    /// `part` (`input` or `output`) and `offset`: the next stretch of that text,
    /// [`crate::tools::ToolSlice`].
    ToolCall {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        terminal: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        call: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<u64>,
    },
    /// Adds a todo item to `space`.
    TodoAdd {
        title: String,
        space: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        said: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// Updates a todo item's outcome with optimistic concurrency (`seen`, `version`).
    TodoOutcome {
        task: String,
        #[serde(rename = "next_outcome")]
        outcome: Value,
        seen: Value,
        version: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// Uploads a base64-encoded image for a subsequent `send` or `open`: `{path}`.
    Image {
        data: String,
    },
    /// Puts a space aside (`quiet = true`) or restores it (`quiet = false`).
    SpaceQuiet {
        space: String,
        quiet: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// Previews a Markdown, text or source file or a picture inside `terminal`'s repository:
    /// [`crate::protocol::FileRead`].
    File {
        terminal: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        path: String,
    },
    /// Transcribes a base64-encoded audio recording locally on the host: `{text}`.
    Transcribe {
        audio: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lang: Option<String>,
    },
    /// The Agents a new task can start here: [`crate::protocol::AgentChoices`].
    Agents,
    /// Turns 额度恢复后接着做 on or off for the turn a card showed
    /// ([`crate::cards::Card::continue_after`]). The machine types later because of it.
    ContinueAfter {
        session: String,
        turn: String,
        on: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
    },
    /// What another Agent would be told to go on with a conversation stopped at its usage
    /// limit ([`crate::cards::Card::pass_on`]), and which Agents: [`crate::pass_on::Handover`].
    /// Starts nothing.
    PassOn {
        session: String,
        turn: String,
    },
    /// Starts Agent `to` on it with `text`, as `passon` gave it: `{terminal, tab, space}`.
    /// Refused when the conversation moved on or `text` is no longer what would be said.
    PassOnStart {
        session: String,
        turn: String,
        to: String,
        text: String,
        request: String,
    },
    /// Saved messages holding `query` (at most [`crate::search::LONGEST_QUERY`] characters),
    /// newest first: [`crate::search::Found`]. `before` is a page's `next`; `limit` defaults
    /// to 20, at most 50.
    Search {
        query: String,
        /// The phone's space chip (a display name, not an id). Older machines ignore it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        space_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u64>,
    },
}

impl Op {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Hello { .. } => "hello",
            Self::Push { .. } => "push",
            Self::PushOpen { .. } => "pushopen",
            Self::PushAnswer { .. } => "pushanswer",
            Self::List => "list",
            Self::Read { .. } => "read",
            Self::Send { .. } => "send",
            Self::Keys { .. } => "keys",
            Self::Input { .. } => "input",
            Self::Answer { .. } => "answer",
            Self::Ask { .. } => "ask",
            Self::Trust { .. } => "trust",
            Self::Update { .. } => "update",
            Self::Hooks { .. } => "hooks",
            Self::Chat { .. } => "chat",
            Self::Events => "events",
            Self::Watch { .. } => "watch",
            Self::Resize { .. } => "resize",
            Self::Open { .. } => "open",
            Self::End { .. } => "end",
            Self::Outcome { .. } => "outcome",
            Self::Close { .. } => "close",
            Self::Ping => "ping",
            Self::RelayLearned { .. } => "relaylearned",
            Self::Diff { .. } => "diff",
            Self::Dirs { .. } => "dirs",
            Self::Mkdir { .. } => "mkdir",
            Self::Stop { .. } => "stop",
            Self::SendNow { .. } => "sendnow",
            Self::Quota => "quota",
            Self::LastSession { .. } => "lastsession",
            Self::AddSpace { .. } => "addspace",
            Self::Usage { .. } => "usage",
            Self::ToolCalls { .. } => "toolcalls",
            Self::Backfill { .. } => "backfill",
            Self::ToolCall { .. } => "toolcall",
            Self::Suggestion { .. } => "suggestion",
            Self::Cards { .. } => "cards",
            Self::Modes { .. } => "modes",
            Self::SetMode { .. } => "setmode",
            Self::TodoAdd { .. } => "todoadd",
            Self::TodoOutcome { .. } => "todooutcome",
            Self::Image { .. } => "image",
            Self::SpaceQuiet { .. } => "spacequiet",
            Self::File { .. } => "file",
            Self::Transcribe { .. } => "transcribe",
            Self::Agents => "agents",
            Self::ContinueAfter { .. } => "continueafter",
            Self::PassOn { .. } => "passon",
            Self::PassOnStart { .. } => "passonstart",
            Self::Search { .. } => "search",
        }
    }
}
