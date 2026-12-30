//! Native control requests and the hook facts they carry.
use super::*;
use crate::model::Edit;
use crate::scheme::{Scheme, TermColors};

/// The few hook payload facts the status rules read. Prompt and reply text stay out.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookFacts {
    /// From a Stop or SubagentStop payload that carried the task registry.
    pub background: Option<crate::content::Background>,
    /// Exact workflow task registry when a hook supplied it; absence is unknown.
    #[serde(default)]
    pub workflow_tasks: Option<Vec<String>>,
    pub notification: Option<String>,
    /// The event came from inside a subagent (`agent_id` present), not the parent turn.
    pub subagent: bool,
    /// The running background shells a Stop or SubagentStop listed. Their commands only
    /// ride to the host, which matches them to processes; the stored card keeps the
    /// descriptions alone, since a command line may hold a secret.
    #[serde(default)]
    pub shells: Vec<HookShell>,
    /// A question tool's question and option labels, from a PermissionRequest's
    /// `tool_input`: Claude Code writes the call to its log only once it is answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<(String, Vec<String>)>,
    /// What the tool wrote under each of `question`'s options, in their order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choice_notes: Vec<String>,
    /// A SessionStart's `source` (`startup`, `resume`, `clear`, `compact`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookShell {
    pub id: String,
    pub description: String,
    pub command: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Request {
    Hello {
        major: u32,
    },
    /// From a newer host: hand over every running terminal, then exit.
    Handoff,
    Workspace,
    /// Stable identity of the runtime, for admitting an SSH forward.
    MachineId,
    ClientLeft {
        at: u64,
    },
    ClaimNotification {
        session: String,
        key: String,
        /// When another computer is displaying this workspace, its own receipt.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        desktop: Option<String>,
        /// The bundled desktop can display a scoped approval action if the host can issue one.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        approval: bool,
    },
    /// Consume a handle issued to a desktop notification. It can only allow that request once.
    AllowNotification {
        token: String,
    },
    /// Local-only. Resolve one phone's authenticated read, then consume that exact offer.
    /// Its token is never exposed to the relay or included in an OS notification.
    PhoneApproval {
        id: String,
        target: ControlTarget,
        question: String,
        device: String,
        revision: String,
        expires: u64,
        token: Option<String>,
    },
    RefreshAgents,
    /// Plugins were installed, removed or switched: read them again. The host swaps its
    /// rules and hooks; agents stay as registered at its start.
    ReloadPlugins,
    /// 设置 › 通用 › 详细日志 changed (`verbose_log`): the host logs debug records or stops.
    /// A host before 12-17 answers that it does not know it, and reads the setting when it
    /// next starts.
    VerboseLog {
        on: bool,
    },
    /// The last `bytes` of each of this machine's logs, secrets taken out, for 导出诊断包
    /// (`Reply::Logs`). A host before 12-17 answers that it does not know it.
    DiagnosticLogs {
        bytes: u64,
    },
    RecognitionStatus,
    /// Which registered Agent commands this host's login shell can find.
    AgentCommands,
    /// The choices and login commands for a window on another machine.
    AgentChoices,
    /// Resolve one choice on its own machine. A resume names the workspace's session.
    AgentCommand {
        agent: crate::model::Agent,
        resume: Option<String>,
    },
    /// Each Agent's limits as this host's own window shows them, plugins' readings included:
    /// for a window attached from another machine, which cannot read those files. Hosts
    /// before it answer with an error.
    Quotas,
    /// Installs a catalog plugin on this host's machine, as `fibo plugins install
    /// <id>@<version>` run there would, then reloads plugins: for a window attached from
    /// another machine, whose plugin page installs on the machine it shows. Unconfirmed,
    /// one that must be asked about answers `PluginInstall::Ask` and changes nothing.
    /// Hosts before it answer with an error.
    InstallPlugin {
        id: String,
        version: String,
        /// Offer::fingerprint, required even when no question was needed.
        package: String,
        replacing: Option<crate::plugin::PluginTarget>,
        /// The exact question returned by Ask, never a bare yes.
        confirmation: Option<String>,
    },
    /// The plugins installed on this host's machine. Hosts before it answer with an error.
    Plugins,
    ChangePlugin {
        target: crate::plugin::PluginTarget,
        change: PluginChange,
        force: bool,
    },
    WatchRecognition,
    /// A fifteen-second measurement stream, cancelled by disconnecting this socket.
    Diagnose,
    /// Scan only repositories reached from the local host's workspace.
    ScanWorktrees,
    /// Act only if this terminal is still alive and outside every layout.
    RecoverTerminal {
        id: String,
        place: bool,
    },
    ReclaimWorktree {
        path: String,
        head: String,
        entire: bool,
    },
    Hook {
        runtime: crate::model::Agent,
        pid: u32,
        cli_session_id: String,
        transcript: String,
        ended: bool,
        event: Option<String>,
        #[serde(default)]
        facts: HookFacts,
        /// The terminal the hook's environment names (`TERMINAL_ENV`); absent outside one.
        #[serde(default)]
        terminal: Option<String>,
        /// Per-terminal capability token (`HOOK_TOKEN_ENV`) proving ownership of `terminal`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
        /// The working directory the hook reports; stands in until the transcript exists.
        #[serde(default)]
        cwd: String,
    },
    /// A change to the workspace. With `request` it takes effect once however often it
    /// is sent: a resend gets the first outcome back (the workspace if it was applied,
    /// the same error if it was refused), across disconnects and host restarts.
    Edit {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
        edit: Edit,
    },
    /// A decision using an exact outcome version. Replays return its original version.
    DecideOutcome {
        edit: Edit,
        version: String,
        request: Option<RequestId>,
    },
    /// Completing a particular execution from a live pane. An older host must
    /// not process a decision whose observed execution it cannot check.
    DecideRunOutcome {
        edit: Edit,
        version: String,
        request: Option<RequestId>,
        run: crate::model::AgentRun,
    },
    /// Makes this directory a space or uses the existing one. A named replay looks up
    /// the original space by ID, including after it moves to another directory.
    AddFolderSpace {
        path: String,
        request: Option<RequestId>,
    },
    Launch {
        id: String,
        space: String,
        argv: Vec<String>,
        cwd: String,
        cols: u16,
        rows: u16,
        /// Hosts before it start every terminal dark.
        #[serde(default)]
        scheme: Scheme,
        /// A user's theme; hosts before it read `scheme`, the nearest built-in.
        #[serde(default)]
        colors: Option<TermColors>,
        /// The Agent `argv` starts and with what: kept as evidence of the conversation it
        /// runs (`Workspace::agent_starts`). Hosts before it ignore it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<crate::model::AgentStart>,
    },
    /// Starts a terminal and places its tab in one host transaction. An older host rejects
    /// the whole request before starting a shell.
    LaunchTab {
        launch: Box<Request>,
        tab: crate::model::Tab,
        /// An explicit request to start work on this to-do, checked before a new launch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_to_start: Option<String>,
    },
    /// Opens a plain shell in a new tab or split. The host resolves the current
    /// directory and places the terminal atomically. Following a successful workspace
    /// receipt, the same stream carries Attached, the screen snapshot and READY.
    OpenTerminal {
        launch: Box<Request>,
        cwd_source: Option<String>,
        place: Box<Edit>,
        /// The new tab ID or the observed tab containing the split target.
        tab: String,
    },
    /// A named phone open. With no launch, returns its receipt or the workspace from
    /// which to plan a first launch. The host rechecks the same receipt at the write.
    RemoteOpen {
        request: RequestId,
        fingerprint: String,
        launch: Option<Box<Request>>,
    },
    /// Starts a named phone open in a fresh worktree under an existing space's Git checkout.
    /// A distinct request keeps older hosts from silently launching without the worktree.
    RemoteOpenWorktree {
        request: RequestId,
        fingerprint: String,
        launch: Option<Box<Request>>,
        name: String,
    },
    /// Starts 总管 (`Workspace::manager`) in its own space. With `agent` it starts a new
    /// conversation, without it the last one goes on. Only a confirmed replacement
    /// names the running terminal it may end.
    StartManager {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<crate::model::Agent>,
        terminal: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replace_terminal: Option<String>,
    },
    /// 换人 and what 总管 asks the user (`crate::handover`). Offered where the workspace has
    /// a `manager_desk`; a host from before it refuses.
    ManagerDesk(crate::handover::DeskAsk),
    /// Starts ordinary work for a to-do beside an observed pane, in one host transaction.
    LaunchTaskSplit {
        launch: Box<Request>,
        tab: String,
        target: String,
        axis: crate::layout::Axis,
        task: String,
    },
    /// Starts a desktop view without input. Only an explicit ClaimInput on this
    /// stream can make it the writer. Plain Attach watchers cannot claim.
    WatchPane {
        id: String,
        clipboard: bool,
    },
    /// Valid only on an interactive pane's existing stream, for that terminal alone.
    ClaimInput,
    Attach {
        id: String,
        takeover: bool,
        /// Only looks: never becomes the writer and never sizes the terminal, however
        /// many writers come and go (`fibo remote`'s watch). Hosts before it ignore it.
        #[serde(default)]
        watch: bool,
        /// A window on another machine: while it is the writer and working here, what
        /// programs copy to this machine's clipboard is sent to it (CLIPBOARD frames).
        /// Hosts before it ignore it; one without it never gets that frame.
        #[serde(default)]
        clipboard: bool,
    },
    Input {
        bytes: Vec<u8>,
        /// Mouse reports: dropped while the program is behind on reading, so a full
        /// input queue never cuts one in half. Hosts before it write them all.
        #[serde(default)]
        lossy: bool,
    },
    Resize {
        cols: u16,
        rows: u16,
        /// One cell in device pixels, for size reports and the pty's pixel size; 0 if unknown.
        #[serde(default)]
        cell_width: u32,
        #[serde(default)]
        cell_height: u32,
    },
    /// The window switched between light and dark: repaint this terminal's defaults.
    Scheme(Scheme),
    /// The same for a user's theme. Sent only to a host of this build: one before it
    /// would drop the connection on a request it cannot read.
    Colors(TermColors),
    /// Cmd+K: drop scrollback and the rows above the cursor (no-op in the alternate screen).
    ClearHistory,
    /// The request, its workspace reply as a `WorkspaceDelta` against the stamp given.
    Brief(Option<u64>, Box<Request>),
    /// As `Brief`, and of the rest of the workspace only the fields that changed go.
    BriefAll(Option<u64>, Box<Request>),
    TerminalCwd {
        id: String,
    },
    /// Old clients have no evidence of which execution the user selected.
    StopAgent {
        id: String,
    },
    StopRun(crate::model::AgentRun),
    Stop {
        id: String,
    },
    /// Reads the next stretch of a conversation's log that its first read skipped, on a thread
    /// and a connection of its own at low priority, so a long log holds nothing else up.
    Backfill {
        session: String,
    },
    /// Search saved user and Agent messages in the palette's visible sessions.
    SearchMessages {
        query: String,
        sessions: Vec<String>,
        before: Option<MessagePosition>,
        /// For a phone: secrets are hidden in the whole message before its passage is cut out,
        /// and one that matches only inside a secret is left out.
        #[serde(default)]
        redacted: bool,
    },
    /// Open the exact saved message selected in the desktop search results.
    ReadSearchMessage {
        position: MessagePosition,
        generation: String,
    },
    /// A phone's chat view: one conversation's user and Agent messages from the index,
    /// oldest first. `after` gives those newer than a `seq`; otherwise the newest `limit`,
    /// or those older than `before`.
    Chat {
        session: String,
        #[serde(default)]
        after: Option<i64>,
        #[serde(default)]
        before: Option<i64>,
        limit: usize,
        /// Each Agent message also carries its [`ChatTools`].
        #[serde(default)]
        tools: bool,
    },
    /// A phone opening a stretch of work: the tool calls logged before the Agent message
    /// `seq` and after the message before it (no `seq`: after the last message), oldest
    /// first, from past the `after` cursor. Rows only: their raw lines are the caller's to
    /// read, without the host's lock.
    ToolCalls {
        session: String,
        #[serde(default)]
        seq: Option<i64>,
        #[serde(default)]
        after: Option<i64>,
        limit: usize,
        #[serde(default)]
        last: Option<usize>,
        /// With no `seq`: the stretch that ended where the turn was last stopped, not the one
        /// after it (empty until it answers). A host before this reads it as absent.
        #[serde(default)]
        stopped: bool,
    },
    /// One tool call by its id, and where its raw lines are.
    ToolCall {
        session: String,
        call: String,
    },
    /// Output behind a failed test on the displayed turn, at its exact recorded location.
    ReadTestOutput {
        session: String,
        turn: String,
        source: crate::content::Source,
    },
    /// 交给另一个 Agent 接着做: what it would be told, and starting it.
    PassOn(crate::pass_on::PassOn),
    /// The files this session's current turn changed, read from its log when asked.
    TurnChanges {
        session: String,
    },
    /// What the turn did to one of them, read from the places `TurnChanges` named.
    TurnFile {
        session: String,
        log: u64,
        path: String,
        lines: Vec<u64>,
    },
    /// Scripts and other Agents: the last `rows` rows of a terminal as plain text.
    ReadScreen {
        id: String,
        rows: usize,
    },
    /// Approval details from the conversation and turn that still own this terminal.
    ReadApproval {
        id: String,
        target: ControlTarget,
    },
    /// Which conversation an unbound Agent's screen shows, tied to it when beyond doubt:
    /// [`Reply::ScreenAssociated`].
    AssociateScreen {
        id: String,
    },
    /// What the Agent in a terminal offers as your next prompt: [`Reply::InputSuggestion`].
    InputSuggestion {
        id: String,
    },
    /// The pull request of the branch a session's folder is on, read with `gh` on this
    /// computer when someone looks: [`Reply::PrStatus`]. A host before this refuses it, which
    /// the window reads as no pull request.
    PrStatus {
        session: String,
    },
    /// Branches for the visible folders on this host, in the order requested.
    GitBranches {
        dirs: Vec<String>,
        /// A true entry requests ahead/behind for the space at that index.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        upstream: Vec<bool>,
    },
    /// The net Git worktree changes in the given terminal's current folder:
    /// [`Reply::GitChanges`].
    GitChanges {
        terminal: String,
    },
    /// The same native worktree view plus evidence for verified restores.
    GitReview {
        terminal: String,
    },
    /// Preview a worktree operation or spend a ticket previously issued by this host.
    /// An older host rejects the request and can still show its read-only diffs.
    Revert(revert::Action),
    /// `fibo run`, just before it types its task in: `start`'s first message is the one the
    /// terminal's Agent gets now, kept as `Workspace::agent_starts` the way a `Launch`'s start
    /// is. Not at launch: a run that never hands its task over has started nothing. Ignored
    /// once the terminal runs a conversation; hosts before it refuse it.
    HandingOver {
        id: String,
        start: crate::model::AgentStart,
    },
    /// Scripts and other Agents: text placed in a terminal as a paste, then Enter when
    /// `submit`. Goes in beside whoever is typing there.
    SendText {
        /// Restricts a chat message to this current conversation; None permits shell input.
        #[serde(default)]
        session: Option<String>,
        id: String,
        text: String,
        submit: bool,
    },
    /// `SendText`, `SendTurn` or `SendPictures` for someone who cannot see the input box: when
    /// it holds words nobody sent, nothing is typed and the reply is [`super::Reply::DraftHeld`].
    /// Hosts before 12-24 refuse it.
    UnlessDraft(Box<Request>),
    /// Join only the draft returned to the phone. An older host must reject the
    /// confirmation instead of treating an empty box as an ordinary send.
    JoinDraft {
        message: Box<Request>,
        instance: String,
    },
    /// A guarded chat message using the Agent's queue or steer key.
    SendTurn(TurnInput),
    /// Pastes pictures, verifies the attachments and sends the message as one write.
    SendPictures(PictureInput),
    /// A picture another computer's window was given for a terminal here (pasted or
    /// dropped), PNG, JPEG, GIF or WebP as base64: kept on this machine as a phone's is.
    /// Replies `Text`, its path here, for the window to paste. Hosts before it refuse it.
    SaveImage {
        data: String,
    },
    /// A regular file dropped on a desktop terminal. Only the basename and
    /// base64 content cross the link. The host chooses the destination.
    SaveFile {
        name: String,
        data: String,
    },
    /// The folders in `path` on this machine (`~` is its home) for another computer's
    /// window choosing a space's folder: `Dirs`. Hosts before it refuse it.
    ListDirs {
        path: String,
        /// Part of the child name, applied before the host limits its reply.
        #[serde(default)]
        query: String,
    },
    /// One new folder there, in an existing one: `Text`, its full path. Hosts before it
    /// refuse it.
    MakeDir {
        path: String,
    },
    /// Resolve the sibling folder and list local starting branches on the owning host.
    WorktreeOptions {
        from: String,
    },
    /// A session's own git worktree (`new_worktree`): a new `fibo/<name>` branch from the
    /// selected local branch or current HEAD of the repository `from` is in, checked out beside that repository.
    /// `Text`, its path; on failure nothing it made is left. Hosts before it refuse it.
    NewWorktree {
        from: String,
        name: String,
        base: Option<String>,
    },
    /// `fibo run`: each time the Agent in `child` ends a turn (done, a question, an
    /// error), its last reply goes into `parent`'s Agent input, wrapped as
    /// `<fibo from=…>`, once that Agent is idle. Ends when either terminal exits.
    ReportToSession {
        child: String,
        parent: String,
        parent_session: String,
    },
    /// The workbench's 允许一次 / 拒绝 on an approval the screen shows. The host reads
    /// the screen again and answers only while that same approval is still there.
    AnswerApproval {
        id: String,
        question: String,
        allow: bool,
    },
    /// As `AnswerApproval` allowing, but takes the menu's 「don't ask again」 option
    /// (this session, this command); refused when the menu shows none.
    AnswerAlways {
        id: String,
        question: String,
    },
    /// A remote answer with the prompt and scope checked after any saved receipt.
    AnswerPrompt(ApprovalAnswer),
    /// Keep these disjoint from the old unscoped wire shapes: an old host
    /// must refuse rather than silently dropping the observed instance.
    AnswerInstance {
        instance: String,
        answer: ApprovalAnswer,
    },
    AnswerQuestion {
        id: String,
        target: ControlTarget,
        instance: String,
        answer: String,
    },
    WaitKey {
        id: String,
        target: ControlTarget,
        instance: String,
        key: String,
    },
    /// A paired phone must supply the observed startup prompt. A direct
    /// terminal command still checks the prompt at the head of the writer.
    AnswerFirst {
        id: String,
        instance: Option<String>,
        answer: FirstAnswer,
    },
    /// Older windows supplied only the pane id. Refuse these explicitly.
    Interrupt {
        id: String,
    },
    AwaitInterrupt {
        id: String,
    },
    /// An Agent action bound to what its client saw, including across its individual keys.
    ControlAgent {
        id: String,
        target: ControlTarget,
        action: AgentControl,
    },
    Modes(crate::modes::ModeRequest),
    /// Typing, keys or an approval answer (`SendText`, `SendKeys`, `SendInput`,
    /// `AnswerApproval`, `AnswerAlways`, `AnswerInstance`, `AnswerFirst`, `WaitKey`, `AnswerQuestion`, `ControlAgent`) run
    /// at most once under `request`: a resend after a lost reply gets the first outcome
    /// back (a phone or another computer that reconnected). Edits name themselves.
    Once {
        request: RequestId,
        inner: Box<Request>,
    },
    /// Only check the original named input's receipt. A key alone cannot prove
    /// which operation succeeded. A missing receipt must never start a new action.
    ConfirmInput {
        request: RequestId,
        inner: Box<Request>,
    },
    /// Named keys (`enter`, `esc`, `up`, `ctrl-c`, a single character…) typed into a
    /// terminal in order, beside whoever is typing there; arrows follow the program's
    /// cursor-key mode. For clients with no keyboard of their own, such as a phone.
    SendKeys {
        id: String,
        keys: Vec<String>,
    },
    /// Bytes as a terminal emulator encodes keys and pastes, typed into a terminal beside
    /// whoever types there: another desktop's pane on this machine (`fibo remote`).
    SendInput {
        id: String,
        bytes: Vec<u8>,
    },
    /// Scripts, other Agents and other clients: the sessions' states now, then every
    /// change as it happens, until this socket closes (`fibo events`).
    Subscribe,
    /// `fibo split` asks before it starts anything: `Size`, the new pane's cells,
    /// when the pane, at the size it is shown now, has room for both halves of that split.
    SplitRoom {
        target: String,
        axis: crate::layout::Axis,
        share: u16,
    },
    /// Turns phones on a relay on or off, or moves them to another relay. The host keeps
    /// `fibo remote --relay` running while it is on.
    RemoteConfigure {
        enabled: bool,
        relay: String,
        /// The relay's registration key: None keeps the one saved, empty clears it.
        key: Option<String>,
        /// More relays the machine stays on beside `relay`: None keeps the saved list.
        /// A relay listed without a key keeps the key saved for it.
        #[serde(default)]
        also: Option<Vec<RemoteRelay>>,
    },
    /// Pairs one more phone; replies `Text`, its pairing link.
    RemotePair {
        name: String,
        /// view, answer or full.
        role: String,
    },
    /// Pairs another computer through the relay, with full control, as `fibo remote pair
    /// --computer` does; replies `Text`, its link. Refused while this machine is off the relay.
    RemotePairComputer {
        name: String,
    },
    /// `fibo remote join` here: keeps `link` and adds the machine it names to machines.json;
    /// replies `Text`, what was done. What another computer that controls this one sends
    /// so this one looks back at it (「也配反方向」); an older host refuses it as unknown.
    RemoteJoin {
        link: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    RemoteDevice {
        device: String,
        change: RemoteChange,
    },
    /// From `fibo remote --relay`: who is on now; the host passes it to the app.
    RemoteReport {
        /// The reporting child supplies this on every snapshot.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker: Option<String>,
        #[serde(flatten)]
        live: RemoteLive,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_report_keeps_the_native_shape_of_an_old_report() {
        let live = RemoteLive {
            state: RemoteState::Connected,
            ..Default::default()
        };
        let legacy = serde_json::json!({ "RemoteReport": live });
        let decoded: Request = serde_json::from_value(legacy.clone()).unwrap();
        assert!(matches!(
            decoded,
            Request::RemoteReport { worker: None, .. }
        ));
        assert_eq!(serde_json::to_value(decoded).unwrap(), legacy);

        let named = Request::RemoteReport {
            worker: Some("worker-id".to_owned()),
            live: live.clone(),
        };
        let named = serde_json::to_value(named).unwrap();
        assert_eq!(named["RemoteReport"]["worker"], "worker-id");
        let older: RemoteLive = serde_json::from_value(named["RemoteReport"].clone()).unwrap();
        assert_eq!(older, live);
    }
}
