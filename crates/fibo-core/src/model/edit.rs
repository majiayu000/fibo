//! What a sender asks of the workspace: one `Edit`, applied by `Workspace::edit`.
use super::*;

/// Projected per session. Only closing a reviewed pane depends on the input count.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunStamp {
    pub token: String,
    pub input: Option<u64>,
}

/// One Agent execution in a terminal. The token belongs to its observing host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRun {
    pub terminal: String,
    pub session: String,
    pub token: String,
}

/// The tabs and panes the user agreed to close, independent of their order
/// and split ratios. Sorted keys also keep named retries identical.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceRemoval {
    pub id: String,
    pub tabs: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
}

/// A control submits the single field it displayed, even if the workspace was
/// refreshed while a menu was open. Other fields belong to their own controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Setting {
    Notifications {
        seen: bool,
        value: bool,
    },
    Sound {
        seen: bool,
        value: bool,
    },
    StaleDays {
        seen: u32,
        value: u32,
    },
    AwayMinutes {
        seen: u32,
        value: u32,
    },
    DefaultAgent {
        seen: Agent,
        value: Agent,
    },
    /// Sent only to a host whose `RecognitionStatus::keep_awake` is there: one from before it
    /// drops the connection.
    KeepAwake {
        seen: bool,
        value: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Edit {
    /// Legacy full writes have no field identity. Only a replay can succeed.
    Settings(Settings),
    SetSetting(Setting),
    AddSpace(Space),
    /// Only the name shown when the editor opened can be replaced.
    RenameSpace {
        id: String,
        seen: String,
        name: String,
    },
    /// The pinned folder when the picker opened, even if empty.
    SetSpaceDir {
        id: String,
        seen: String,
        cwd: String,
    },
    AddTask(Task),
    /// A phone submits the user's words. Resolve the new ID and default Agent
    /// on first application, never while reconstructing a retry.
    NoteTask {
        space: String,
        title: String,
        description: String,
    },
    /// A todo noted in a conversation, remembered as where it came from.
    AddTaskFrom {
        task: Task,
        session: Option<String>,
    },
    UpdateTask(Task),
    /// Update the fields changed in the form based on the task it opened.
    EditTask {
        before: Box<Task>,
        after: Task,
    },
    /// Attach or remove one exact record on a criterion that still exists.
    TaskEvidence {
        task: String,
        criterion: String,
        evidence: CriterionEvidence,
        attach: bool,
    },
    /// Progress written back on a todo. Never changes what the user wrote or its outcome.
    AddTaskNote {
        task: String,
        session: Option<String>,
        text: String,
        /// The Agent says it is done; `text` is the evidence. Older senders leave it out.
        #[serde(default)]
        done: bool,
    },
    /// The day to look at a todo again, `YYYY-MM-DD`; None clears it. Never changes
    /// what the user wrote. A host older than this refuses it as an unknown edit.
    SetTaskDue {
        task: String,
        due: Option<String>,
    },
    /// Writes the named parts of a todo's step, adding the step when the todo has none of
    /// that name. Sent only to a host that lists `Workspace::task_steps`.
    SetTaskStep {
        task: String,
        step: String,
        /// The conversation writing it, when it is one.
        from: Option<String>,
        changes: Vec<StepChange>,
        /// The answers offered with the question in `changes`. An older host drops them, and
        /// the window then offers only what the question itself names.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ways: Vec<String>,
    },
    RemoveTaskStep {
        task: String,
        step: String,
    },
    /// A relative reminder stays relative on the wire, including on retries.
    SnoozeTask {
        id: String,
        seen: Outcome,
    },
    SnoozeSession {
        id: String,
        seen: SeenSession,
    },
    SetTaskOutcome {
        id: String,
        outcome: Outcome,
        /// The outcome the sender saw; the edit is refused when it changed since.
        /// `Workspace::stamp` fills it from the sender's copy. Scripts may leave it out.
        #[serde(default)]
        seen: Option<Outcome>,
    },
    /// A delayed "complete together" must still refer to this session's todo.
    CompleteLinkedTodo {
        id: String,
        session: String,
        seen: Outcome,
    },
    SetPendingTask {
        terminal: String,
        task: Option<String>,
    },
    /// Opens a tab. Panes it names that another tab shows move here, and a tab left
    /// without panes closes. Refused if the id is taken: it never overwrites a tab.
    CreateTab {
        tab: Tab,
    },
    /// An empty title hands the name back to what runs in the tab.
    RenameTab {
        id: String,
        title: String,
    },
    /// Removes the tab; the host stops every terminal it held. With `expect`, the
    /// terminals the user agreed to end: refused if the tab holds others by now.
    CloseTab {
        id: String,
        #[serde(default)]
        expect: Option<Vec<String>>,
    },
    /// Takes one terminal out of its tab, closing the tab with its last pane; the host
    /// stops that terminal.
    ClosePane {
        terminal: String,
    },
    /// Places a terminal no tab shows yet beside `target`, in `target`'s tab, applied
    /// to the layout as it is then, so it never undoes a change made meanwhile.
    SplitPane {
        target: String,
        terminal: String,
        axis: Axis,
        before: bool,
        /// The new pane's share of the space it splits, in basis points.
        share: u16,
        /// Split by the user's hand: placed even where the halves come out cramped,
        /// which scripts and other Agents (`fibo split`) are refused.
        #[serde(default)]
        forced: bool,
    },
    /// `terminal` dropped on `target`: half of its space on `side` (axis, before), out of
    /// whichever tab showed it; with no side, the two in one tab trade places.
    MovePane {
        terminal: String,
        target: String,
        side: Option<(Axis, bool)>,
    },
    /// Drags the divider at `path`; each side must still contain its original anchor.
    /// A distinct wire name makes older hosts reject this identity-checked request.
    ResizeDivider {
        tab: String,
        path: Vec<bool>,
        axis: Axis,
        anchors: [String; 2],
        /// The first side's share, in basis points.
        ratio: u16,
    },
    /// A terminal relaunched in place of an interrupted one takes its pane.
    ReplacePane {
        old: String,
        new: String,
    },
    SetOutcome {
        id: String,
        outcome: Outcome,
        /// What the sender saw: refused when the outcome changed or the Agent began
        /// another turn since. `Workspace::stamp` fills it. Scripts may leave it out.
        #[serde(default)]
        seen: Option<SeenSession>,
    },
    /// Settles an outstanding session in the cleanup queue, while it still has no live work.
    CleanupSession {
        id: String,
        outcome: Outcome,
        seen: SeenSession,
    },
    /// A request from an old client can replay its receipt, never acquire a target.
    CompleteReview {},
    /// A different wire name prevents an older host ignoring the binding.
    AcceptReview {
        id: String,
        seen: SeenSession,
        version: String,
        run: Option<AgentRun>,
        input: Option<u64>,
    },
    /// Close after a separately confirmed completion. Never repeats the decision.
    CloseCompleted {
        run: AgentRun,
        input: u64,
        turn: String,
        /// Only a failure already shown when the user marked the pane may close it.
        #[serde(skip_serializing_if = "Option::is_none")]
        failed_at: Option<u64>,
        version: String,
    },
    /// Keep the session's own outcome when closing on a todo receipt. A
    /// distinct wire name makes an older host refuse the conditional close.
    CloseTaskPane {
        task: String,
        task_version: String,
        run: AgentRun,
        input: u64,
        turn: String,
        failed_at: Option<u64>,
        version: String,
    },
    AssignTask {
        id: String,
        task: Option<String>,
    },
    SaveSessionTask {
        session: String,
        task: Task,
    },
    /// Names a conversation; an empty name hands it back to the CLI and the first ask.
    RenameSession {
        id: String,
        name: String,
    },
    /// Puts a tab before another one, or last; the strip shows tabs in this order.
    MoveTab {
        id: String,
        before: Option<String>,
    },
    /// A distinct wire name keeps older hosts from ignoring the confirmed tabs.
    DeleteSpace(SpaceRemoval),
    /// 先不管 or 接着管 a space. Refused for the last space still attended to.
    SetSpaceQuiet {
        id: String,
        quiet: bool,
    },
    /// Puts a running terminal's session in the sidebar's 置顶, last, or takes it off.
    /// Hosts before it refuse it; a window sends it only to a host that lists pins.
    PinTerminal {
        id: String,
        pinned: bool,
    },
    /// The turn `turn` of `session` was looked at in some window.
    SeeTurn {
        session: String,
        turn: String,
    },
    /// Ticks or unticks 额度恢复后接着做 on the card showing `turn` of `session`. Sent only
    /// to a host that lists `Workspace::scheduled`.
    ContinueAfterQuota {
        session: String,
        turn: String,
        on: bool,
    },
    /// Ticks 到期自动开工 for a todo, with the Agent and folder to start it in; None unticks
    /// it. Sent only to a host that lists `Workspace::scheduled`.
    StartTaskWhenDue {
        task: String,
        start: Option<TaskStart>,
    },
    /// The user's yes to a start that was missed while nothing could run.
    StartMissedTask {
        task: String,
    },
    /// Link an existing session to a review item, or remove that exact link.
    ReviewBranch {
        parent: String,
        child: String,
        attach: bool,
    },
}

/// The part of a session an outcome edit depends on, as its sender saw it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenSession {
    pub outcome: Outcome,
    /// The turn the sender judged (`Content::turn_key`); empty with no content.
    pub turn: String,
}
