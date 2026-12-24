//! Terminal cards shown by the desktop and the phone.
use crate::asks::{HooksAsk, TrustAsk, UpdateAsk};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Space {
    pub id: String,
    pub name: String,
    pub cwd: String,
    /// How many conversations wait for you in it, only on a space put aside: they are not
    /// listed. None elsewhere and from hosts before 12-24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<u32>,
}

/// A running terminal and what its Agent is doing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Card {
    #[serde(default)]
    pub agent_name: String,
    #[serde(default)]
    pub controls: Option<AgentControls>,
    pub id: String,
    pub space: String,
    pub tab: String,
    pub cwd: String,
    pub phase: Phase,
    pub agent: Option<String>,
    pub session: Option<String>,
    /// Execution token issued by the host. Required to interrupt a working turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    pub title: Option<String>,
    /// The approval it asks, when it asks one.
    pub approval: Option<String>,
    /// Scope for answers and single menu keys. Absent on display-only cards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_instance: Option<String>,
    /// What it waits on the user for.
    pub waiting: Option<String>,
    /// Machine-readable category of `waiting`, derived from the canonical untranslated
    /// wait reason so clients never need to regex-match localized host wording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_kind: Option<WaitKind>,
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
    /// It asks to have changed hooks reviewed before anything else; `hooks` goes on without.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hooks: Option<HooksAsk>,
    /// The board column the host put it in (`status_group::Column::key`: needs,
    /// running, review, done, stale); absent for shells, for conversations off the
    /// board, and from hosts before 11-05.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// An Agent runs here but no conversation is tied to it (e.g. a Codex on the shared
    /// daemon): `agent` says which, this says so in the user's words. Phase stays `shell`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Why, and what to do about it, when the host knows; none from hosts before 12-24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_why: Option<String>,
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
    /// While running, what the log says it does now (`运行 cargo test`, `改 chat.tsx`) or the
    /// subagents it waits for; on a finished or stopped turn, what it left running; in the
    /// background, what will wake it; on a failed one, what it stopped on (`额度用完 · 今天
    /// 22:20 恢复`), none when the host does not know the error or is from before 12-24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
    /// The whole error a failed turn ended on, secrets hidden and cut to a bound. Only while
    /// the state is 出错了; none from hosts before 12-24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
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
    /// How many of them run, stopped and ended, in the words of the sidebar's own line; none
    /// without any, and from hosts before 12-24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagents_line: Option<String>,
    /// 额度恢复后接着做, when there is something to tick or say; none from hosts before 12-23.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continue_after: Option<ContinueAfter>,
    /// The space whose 先不管 covers this terminal, when it is not `space`: a phone that held
    /// this card can then say why it went.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
    /// The Agent it was opened to start, while no conversation is known; from hosts since 12-24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch: Option<crate::others::Launch>,
    /// The Agents this conversation, stopped at its usage limit, can be handed to (as `agent`
    /// spells them); none when it is not offered, and from hosts before 12-24.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pass_on: Vec<String>,
    /// What the Agent wrote under each numbered option of `waiting`, in their order; an empty
    /// one has none. None from hosts before 12-24.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choice_notes: Vec<String>,
    /// Besides its options the question takes the user's own words, as `keys` with `answer`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own_answer: bool,
}

/// 额度恢复后接着做 as a card shows it: the box, and what will happen, what holds it back or
/// what came of it, in the host's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContinueAfter {
    /// None: nothing to tick any more.
    pub ticked: Option<bool>,
    pub line: Option<String>,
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
    /// A Codex follow-up with its own key to open it, before numbers can select.
    QueuedQuestion,
    /// The input is a scoped answer, not a new user message. Choices are optional.
    Question,
    /// Interactive terminal menu / dialog whose options aren't parsed into buttons.
    Menu,
    /// Claude's menu to start on a plan: `2` starts and asks before each edit, `1` starts in
    /// auto mode, `3` takes words on what to change. Phones from before it read it as `Menu`.
    Plan,
    /// Claude's plan menu when option `1` switches to bypass permissions: only `2` (start
    /// and ask before edits) and `3` (change plan) are offered as buttons; `1` is never shown.
    /// Older phones (including ones that offer `1` for `Plan`) fall back to ↑ ↓ Enter keys.
    PlanManual,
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
    /// Whether `toolcalls` can read this Agent's calls back; none from hosts before 12-24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<bool>,
}
