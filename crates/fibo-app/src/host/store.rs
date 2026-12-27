//! The client's link to the host: the socket, the in-flight user action, background
//! syncs and the recognition status the host pushes. Views never call `rpc` themselves.
use super::brief::Understood;
use super::feed::Feed;
use crate::connection::{RecognitionConnection, StatusLink};
use fibo_core::delivery::Settled;
use fibo_core::{model::*, protocol::*};
use futures::channel::mpsc::UnboundedSender;
use std::{
    collections::{HashSet, VecDeque},
    future::Future,
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

/// A host restart drops the status link for a moment and it reconnects on its own;
/// only an outage longer than this is worth telling the user about.
pub const CUT_OFF_NOTICE: Duration = Duration::from_secs(3);
/// The longest a slow refresh of another machine holds back the next one.
const MAX_REST: Duration = Duration::from_secs(10);
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorktreeStart {
    pub name: String,
    pub base: Option<String>,
}

/// A new terminal's slot: whether it splits, its task, the lost pane it replaces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub split: bool,
    pub task: Option<String>,
    pub replace: Option<String>,
    pub another: bool,
    /// New work starts in its own new git worktree (#600).
    pub worktree: Option<WorktreeStart>,
    pub resume: Option<Resume>,
    /// What was picked for this start, while it waits: the Agent, the command and its
    /// folder, and the pane to split. A launch that replaces it replaces them as well, so a
    /// plain terminal asked for last opens no CLI.
    pub agent: Option<Agent>,
    /// The attached host where this queued Agent was chosen.
    pub agent_instance: Option<String>,
    pub run: Option<(String, String)>,
    pub beside: Option<(String, fibo_core::layout::Axis)>,
}

/// A resume follows its queued launch even if the shown space or tab changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resume {
    /// The local command. An attached launch resolves by session id on its host.
    pub command: Option<String>,
    pub cwd: String,
    pub session: String,
    pub start: AgentStart,
}

pub struct Store {
    socket: PathBuf,
    /// A user action is in flight; further actions wait for it.
    busy: bool,
    /// The in-flight user action has taken long enough to show 「正在更新…」.
    slow: bool,
    busy_seq: u64,
    /// A background refresh is in flight; it never blocks input or shows a label.
    syncing: bool,
    sync_again: bool,
    /// What the last background refresh put on the window's error line, while it failed.
    sync_error: Option<String>,
    /// The user action in flight, when it is a request (launches are not).
    in_flight: Option<Request>,
    /// Requests made while another user action was in flight, in order.
    /// A retry also keeps the first attempt that may have reached the Host.
    queued: VecDeque<(Request, Option<SystemTime>)>,
    /// The launch asked for while another action was in flight; it runs after `queued`.
    held_launch: Option<Launch>,
    recognition: RecognitionStatus,
    /// A receipt can announce a replacement before its status arrives. The counters
    /// are per host, so even a matching plugins revision must refresh once then.
    plugins_pending: bool,
    /// When the status link to the host dropped, and why; `None` while it is up.
    cut_off_at: Option<(Instant, String)>,
    /// This outage's one automatic host start was made (`start_host_once`).
    host_started: bool,
    /// Starting a host for this outage failed: nothing reconnects until the user asks.
    host_start_failed: bool,
    /// This host's refreshes, shared with the menu bar; edits go through its `Held`.
    feed: Feed,
    workspace_pending: bool,
    /// The new status link is up but the workspace has yet to reach its announced revision.
    reconnecting_workspace: bool,
    retired_instances: HashSet<String>,
    _recognition_connection: RecognitionConnection,
}

/// Only an explicit refusal of the new read operation allows falling back
/// to the original worktree view. Never replay a mutation or a transport error.
fn read_compatible(
    request: &Request,
    mut ask: impl FnMut(&Request) -> io::Result<Reply>,
) -> io::Result<Reply> {
    let result = ask(request);
    if let Request::GitReview { terminal } = request
        && result.as_ref().is_err_and(|error| {
            error
                .to_string()
                .starts_with("unsupported or invalid request: unknown variant")
        })
    {
        return ask(&Request::GitChanges {
            terminal: terminal.clone(),
        });
    }
    result
}

impl Store {
    pub fn new(socket: PathBuf, status: UnboundedSender<StatusLink>) -> Self {
        let recognition_connection = RecognitionConnection::new(&socket, status);
        let feed = Feed::of(&socket, None);
        Self {
            socket,
            busy: false,
            slow: false,
            busy_seq: 0,
            syncing: false,
            sync_again: false,
            sync_error: None,
            in_flight: None,
            queued: VecDeque::new(),
            held_launch: None,
            recognition: RecognitionStatus::default(),
            plugins_pending: false,
            cut_off_at: None,
            host_started: false,
            host_start_failed: false,
            feed,
            workspace_pending: false,
            reconnecting_workspace: false,
            retired_instances: HashSet::new(),
            _recognition_connection: recognition_connection,
        }
    }
    pub fn socket(&self) -> &Path {
        &self.socket
    }
    /// Background refreshes may observe the conditional close before its reply.
    pub fn closing_completed(&self) -> bool {
        matches!(
            self.in_flight,
            Some(Request::Edit {
                edit: Edit::CloseCompleted { .. } | Edit::CloseTaskPane { .. },
                ..
            })
        )
    }

    pub fn busy(&self) -> bool {
        self.busy
    }
    pub fn slow(&self) -> bool {
        self.slow
    }
    pub fn recognition(&self) -> &RecognitionStatus {
        &self.recognition
    }
    pub fn plugins_changed(&self, revision: u64) -> bool {
        self.plugins_pending || self.recognition.plugins_revision != revision
    }
    /// A disconnected window still holds its last status. Do not present it as live.
    pub fn host_degraded(&self) -> bool {
        !self.link_down() && self.recognition.host_degraded()
    }
    pub fn worker_warnings(&self) -> Option<Vec<String>> {
        let workers = &self.recognition.failed_workers;
        (self.host_degraded() && !workers.is_empty()).then(|| {
            workers
                .iter()
                .map(|worker| worker.warning().to_owned())
                .collect()
        })
    }
    /// A status from the host: the link is up, whatever phase it reports. A host can
    /// say recognition is Interrupted while every connection works; that is not a cut.
    pub fn set_recognition(&mut self, status: RecognitionStatus, have: u64) {
        self.reconnecting_workspace = self.workspace_pending
            || (self.link_down() || self.reconnecting_workspace)
                && status.workspace_revision > have;
        self.cut_off_at = None;
        self.host_started = false;
        self.host_start_failed = false;
        self.recognition = status;
        self.plugins_pending = false;
    }
    /// What the status subscription reported. The last status stays while the link is
    /// down; reconnecting brings a whole new one.
    pub fn take_link(&mut self, link: StatusLink, have: u64) {
        match link {
            StatusLink::Status { instance, status } => {
                if self.observe_instance(&instance) {
                    self.set_recognition(*status, have);
                }
            }
            StatusLink::Lost(error) => self.lost_at(error, Instant::now()),
        }
    }
    pub(super) fn lost_at(&mut self, error: String, at: Instant) {
        if self.cut_off_at.is_none() {
            crate::attach::prepare_launch(&self.socket, None);
            self.cut_off_at = Some((at, error));
        }
    }
    /// Whether the window starts a host for this outage now: once it is cut off, and only
    /// once per outage. The status link alone only retries the old socket, so a host that
    /// died stayed gone behind 「正在重新连接…」 until 「重新连接」 was clicked.
    pub fn start_host_once(&mut self) -> bool {
        if !self.cut_off() || self.host_started {
            return false;
        }
        self.host_started = true;
        true
    }
    /// Starting a host failed; the strip stops saying it is reconnecting.
    pub fn note_start_failed(&mut self) {
        self.host_start_failed = self.link_down();
    }
    pub fn start_failed(&self) -> bool {
        self.host_start_failed
    }
    /// The status link has been down at least `CUT_OFF_NOTICE`.
    pub fn cut_off(&self) -> bool {
        self.cut_off_at
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() >= CUT_OFF_NOTICE)
    }
    /// The status link is down, however briefly.
    pub fn link_down(&self) -> bool {
        self.cut_off_at.is_some()
    }
    /// Why the status link dropped, while it is down.
    pub fn cut_off_reason(&self) -> Option<&str> {
        self.cut_off_at.as_ref().map(|(_, why)| why.as_str())
    }
    /// The revision counter and the delta cache are scoped to a host process.
    pub fn observe_instance(&mut self, instance: &str) -> bool {
        if self.instance() == Some(instance) {
            return true;
        }
        if self.retired_instances.contains(instance) {
            return false;
        }
        if let Some(previous) = self.instance().map(str::to_owned) {
            self.retired_instances.insert(previous);
            self.plugins_pending = true;
        }
        self.feed = Feed::of(&self.socket, Some(instance));
        self.recognition.workspace_revision = 0;
        self.workspace_pending = true;
        self.sync_again |= self.syncing;
        true
    }
    /// A retried write can confirm on the new host before its subscription answers.
    /// Only an action dispatched from the still-current instance may advance it.
    pub fn observe_receipt(&mut self, sent: Option<&str>, received: Option<&str>) -> bool {
        self.current_instance(received)
            || (sent == self.instance()
                && received.is_some_and(|instance| self.observe_instance(instance)))
    }
    pub fn instance(&self) -> Option<&str> {
        self.feed.instance()
    }
    /// The current instance only once a workspace from it has been applied.
    pub fn workspace_instance(&self) -> Option<&str> {
        self.instance().filter(|_| !self.workspace_pending)
    }
    pub fn reconnecting_workspace(&self) -> bool {
        self.reconnecting_workspace
    }
    pub fn current_instance(&self, received: Option<&str>) -> bool {
        self.instance().is_none() || self.instance() == received
    }
    pub fn accept_workspace(&mut self, received: Option<&str>, revision: u64, have: u64) -> bool {
        if !self.current_instance(received) || (!self.workspace_pending && revision < have) {
            return false;
        }
        self.workspace_pending = false;
        if revision >= self.recognition.workspace_revision {
            self.reconnecting_workspace = false;
        }
        true
    }
    /// The host has published a newer workspace than the one at `revision`.
    pub fn behind(&self, revision: u64) -> bool {
        self.workspace_pending || self.recognition.workspace_revision > revision
    }
    /// Whether a status at `revision`, while the window holds `have`, starts a refresh. One
    /// in flight looks at the host's revision again once it lands (`behind`): the host sends
    /// several statuses per change (titles, hints, commands), and each queued another fetch
    /// of the same revision.
    pub fn follow(&self, revision: u64, have: u64) -> bool {
        (self.workspace_pending || revision > have) && !self.syncing
    }
    /// Marks a user action in flight and returns its sequence number.
    pub fn begin_busy(&mut self, request: Option<&Request>) -> u64 {
        self.busy = true;
        self.in_flight = request.cloned();
        self.busy_seq += 1;
        self.busy_seq
    }
    /// Shows 「正在更新…」 if action `seq` is still the one in flight.
    pub fn mark_slow(&mut self, seq: u64) -> bool {
        if self.busy && self.busy_seq == seq {
            self.slow = true;
            return true;
        }
        false
    }
    pub fn end_busy(&mut self) {
        self.busy = false;
        self.in_flight = None;
        self.slow = false;
    }
    /// Independent todo drafts may have identical titles. Only a repeat of
    /// the same named submission can share the first one's receipt.
    pub fn hold(&mut self, request: Request, sent: Option<SystemTime>) {
        let key = repeat_key(&request);
        let repeats = |r: &Request| match (&request, r) {
            (
                Request::Edit {
                    request: Some(id),
                    edit: Edit::AddTask(task),
                },
                Request::Edit {
                    request: Some(other),
                    edit: Edit::AddTask(pending),
                },
            ) => id == other && task == pending,
            _ => key.is_some() && repeat_key(r) == key,
        };
        if self.in_flight.as_ref().is_some_and(repeats)
            || self.queued.iter().any(|(r, _)| repeats(r))
        {
            return;
        }
        self.queued.push_back((request, sent));
    }
    pub fn next_queued(&mut self) -> Option<(Request, Option<SystemTime>)> {
        // A successful save may already have started its Agent. Popping a
        // request now would send it straight back to the tail of this queue.
        (!self.busy).then(|| self.queued.pop_front()).flatten()
    }
    /// Whether a launch may start now; during another action it waits instead, the
    /// latest one asked for (a double click opens one terminal, not two).
    pub fn admit_launch(&mut self, launch: &Launch) -> bool {
        if self.busy {
            self.held_launch = Some(launch.clone());
        }
        !self.busy
    }
    pub fn next_launch(&mut self) -> Option<Launch> {
        (!self.busy).then(|| self.held_launch.take()).flatten()
    }
    /// Whether the launch that waits starts an Agent.
    pub fn agent_waits(&self) -> bool {
        self.held_launch.as_ref().is_some_and(|l| l.agent.is_some())
    }
    /// Starts a background sync unless one is in flight; that one fetches again after.
    pub fn begin_sync(&mut self) -> bool {
        if self.syncing {
            self.sync_again = true;
            return false;
        }
        self.syncing = true;
        self.sync_again = false;
        true
    }
    /// Ends the sync in flight; true when another was asked for meanwhile.
    pub fn end_sync(&mut self) -> bool {
        self.syncing = false;
        std::mem::take(&mut self.sync_again)
    }
    /// Refreshes have their own notice. They can neither replace an action's
    /// receipt nor clear an identically worded error from that action.
    pub fn settle_sync(&mut self, failure: Option<String>) {
        self.sync_error = failure;
    }
    pub fn shown_error<'a>(&'a self, action: Option<&'a str>) -> Option<&'a str> {
        action.or(self.sync_error.as_deref())
    }
    pub fn send(&self, request: Request) -> impl Future<Output = io::Result<Reply>> + use<> {
        let socket = self.socket.clone();
        async move { read_compatible(&request, |ask| crate::attach::ask(&socket, ask)) }
    }

    /// Keep the delivery evidence for a restore. The window must distinguish
    /// an unsent action from lost confirmation and never automatically retry.
    pub fn revert(&self, action: revert::Action) -> impl Future<Output = Settled> + use<> {
        let socket = self.socket.clone();
        async move {
            fibo_core::delivery::attempt_with_timeout(
                &socket,
                &Request::Revert(action),
                Duration::from_secs(120),
            )
        }
    }

    /// A user's request: resent with the same id while the host is away, until it is
    /// confirmed, refused, or `PATIENCE` says its outcome is unknown.
    pub fn deliver(
        &self,
        request: Request,
    ) -> impl Future<Output = (Option<String>, Settled, Option<String>)> + use<> {
        let (feed, brief) = (self.feed.clone(), Understood::of(&self.recognition));
        async move { feed.deliver(request, brief) }
    }
    /// A background refresh: the workspace at the revision the host last announced or newer,
    /// fetched once for this window and the menu bar together (`Feed`).
    pub fn refresh(&self) -> impl Future<Output = io::Result<Reply>> + use<> {
        let feed = self.feed.clone();
        let (brief, revision) = (
            Understood::of(&self.recognition),
            self.recognition.workspace_revision,
        );
        async move { feed.workspace(brief, Some(revision)) }
    }
    /// How long a refresh that took `took` keeps the next one waiting. Another machine's
    /// link is shared with typing there: refreshing at most half the time leaves it room.
    /// This machine's socket has room to spare.
    pub fn rest_after(&self, took: Duration) -> Duration {
        match crate::attach::Host::of(&self.socket).attached() {
            true => took.min(MAX_REST),
            false => Duration::ZERO,
        }
    }
    /// Launches a terminal and places it in a tab, split, or old pane. Remote tabs
    /// can do both in one request. A split from a running shell first asks the host
    /// for that shell's current directory. Given `spaces`, a
    /// new tab whose directory lies in a space inside its own goes to that space. Given
    /// `task`, the terminal is started for that to-do before it is placed, so a split into
    /// the to-do's tab takes it (a split there otherwise does not). Given `worktree`, a
    /// new worktree named after it is made from that directory first and the terminal
    /// starts there; nothing is launched when it can't be made.
    #[allow(clippy::too_many_arguments)]
    pub fn launch(
        &self,
        cwd_source: Option<String>,
        worktree: Option<WorktreeStart>,
        spaces: Option<Vec<Space>>,
        mut request: Request,
        mut place: Edit,
        task: Option<String>,
        start_in: Option<String>,
        direct: bool,
        agent_instance: Option<String>,
    ) -> impl Future<
        Output = (
            Option<String>,
            io::Result<Reply>,
            Option<String>,
            Option<crate::connection::Launched>,
        ),
    > + use<> {
        let socket = self.socket.clone();
        let (feed, brief) = (self.feed.clone(), Understood::of(&self.recognition));
        async move {
            if direct {
                let Some(tab) = start_in else {
                    return (
                        None,
                        Err(io::Error::other("missing destination tab")),
                        None,
                        None,
                    );
                };
                let link = crate::attach::launch_link(&socket);
                let open = Request::OpenTerminal {
                    launch: Box::new(request),
                    cwd_source,
                    place: Box::new(place),
                    tab,
                };
                // The host switches the same stream to the new terminal immediately
                // after a successful receipt. No other request may use it after that.
                let (instance, mut result, error) = feed.launch(open, brief, &link);
                if let Settled::Refused(reason) = &mut result {
                    crate::connection::remote_terminal_refusal(reason);
                }
                return (instance, result.into_result(), error, link.into_stream());
            }
            // Keep one private link through preparation, launch and placement.
            // Only direct launches hand it to a writer. A restored pane stays
            // read-only until the user types.
            let remote = agent_instance.is_some() || crate::attach::Host::of(&socket).attached();
            let link = remote.then(|| match agent_instance {
                Some(instance) => fibo_core::delivery::LaunchLink::pinned(&socket, instance),
                None => fibo_core::delivery::LaunchLink::new(&socket),
            });
            let deliver = |request| match &link {
                Some(link) => feed.launch(request, brief, link),
                None => feed.deliver(request, brief),
            };
            // Keep a successful preparation's connection. NewWorktree has no
            // replay key, so give it the same single attempt as rpc.
            let prepare = |request: &Request| match &link {
                Some(link) => link
                    .deliver(request, Duration::ZERO, |_| request)
                    .into_result(),
                None => rpc(&socket, request),
            };
            // A shell that ended or moved somewhere unreadable keeps the recorded directory.
            if let Some(id) = cwd_source
                && let Ok(Reply::Cwd(current)) = prepare(&Request::TerminalCwd { id })
                // An attached host's folders are on its machine, and it just read this one.
                && (remote || Path::new(&current).is_dir())
                && let Request::Launch { cwd, .. } = &mut request
            {
                *cwd = current;
            }
            if let Some(WorktreeStart { name, base }) = worktree
                && let Request::Launch { cwd, .. } = &mut request
            {
                match prepare(&Request::NewWorktree {
                    from: cwd.clone(),
                    name,
                    base,
                }) {
                    // A tab title becomes the first conversation's manual name.
                    // The worktree only chooses its directory.
                    Ok(Reply::Text(path)) => *cwd = path,
                    Ok(other) => {
                        let why = format!("unexpected reply: {other:?}");
                        return (None, Err(io::Error::other(why)), None, None);
                    }
                    Err(e) => return (None, Err(worktree_refusal(e)), None, None),
                }
            }
            if let Some(spaces) = spaces
                && let Request::Launch { space, cwd, .. } = &mut request
                && let Some(narrower) = narrower_space(&spaces, space, cwd)
                && let Edit::CreateTab { tab } = &mut place
            {
                space.clone_from(&narrower.id);
                tab.space.clone_from(&narrower.id);
            }
            // Commands, resumes and branches can place a remote tab at launch.
            // Running a task again still needs SetPendingTask before placement.
            if remote
                && task.is_none()
                && let Edit::CreateTab { tab } = place
            {
                let (instance, result, sync_error) = deliver(Request::LaunchTab {
                    launch: Box::new(request),
                    tab,
                    task_to_start: None,
                });
                return (instance, result.into_result(), sync_error, None);
            }
            if let (Some(tab_id), Some(task)) = (start_in, &task) {
                let atomic = match place {
                    Edit::CreateTab { tab } => Request::LaunchTab {
                        launch: Box::new(request),
                        tab,
                        task_to_start: Some(task.clone()),
                    },
                    Edit::SplitPane { target, axis, .. } => Request::LaunchTaskSplit {
                        launch: Box::new(request),
                        tab: tab_id,
                        target,
                        axis,
                        task: task.clone(),
                    },
                    _ => {
                        return (
                            None,
                            Err(io::Error::other("invalid task start placement")),
                            None,
                            None,
                        );
                    }
                };
                let (instance, result, sync_error) = deliver(atomic);
                return (instance, result.into_result(), sync_error, None);
            }
            let terminal = match &request {
                Request::Launch { id, .. } => Some(id.clone()),
                _ => None,
            };
            let (mut instance, launched, mut sync_error) = deliver(request);
            // Lost on the way back, it may be running all the same.
            let maybe = matches!(launched, Settled::Unknown { sent: true, .. });
            let placed = match launched.into_result() {
                Ok(reply) if matches!(reply, Reply::Workspace(_)) || sync_error.is_some() => {
                    (|| {
                        if let (Some(task), Some(terminal)) = (task, terminal.clone()) {
                            let pending = Request::Edit {
                                request: Some(RequestId::fresh()),
                                edit: Edit::SetPendingTask {
                                    terminal,
                                    task: Some(task),
                                },
                            };
                            deliver(pending).1.into_result()?;
                        }
                        let place = Request::Edit {
                            request: Some(RequestId::fresh()),
                            edit: place,
                        };
                        let (landed, placed, error) = deliver(place);
                        instance = landed;
                        sync_error = error;
                        placed.into_result()
                    })()
                }
                Ok(_) => Err(io::Error::other("launch response missing")),
                Err(e) if !maybe => return (instance, Err(e), None, None),
                Err(e) => Err(e),
            };
            if placed.is_err()
                && let Some(terminal) = terminal
            {
                stop_unplaced(prepare, terminal);
            }
            (instance, placed, sync_error, None)
        }
    }
}

/// A launched terminal whose placing failed runs with no pane to show or close it, and
/// trying again starts another: it is stopped once the host shows it unplaced. When the
/// host shows it placed after all (an edit whose reply was lost), or cannot be asked (a
/// slow attached host), it keeps running. `Stop` is as old as `Launch`, so any host takes it.
fn stop_unplaced(ask: impl Fn(&Request) -> io::Result<Reply>, terminal: String) {
    match ask(&Request::Workspace) {
        Ok(Reply::Workspace(w)) if w.terminal_tab(&terminal).is_none() => {}
        _ => return,
    }
    if let Err(e) = ask(&Request::Stop { id: terminal }) {
        log::warn!("停下没放进画面的终端失败: {e}");
    }
}

pub fn record_left(socket: &Path, at: u64) {
    if let Err(e) = rpc(socket, &Request::ClientLeft { at }) {
        log::warn!("记录离开时间失败: {e}");
    }
}
/// Other pending actions deliberately coalesced by the window.
pub fn repeat_key(request: &Request) -> Option<String> {
    match request {
        Request::Edit { edit, .. } => match edit {
            Edit::AddSpace(_) => Some("add space".into()),
            Edit::SaveSessionTask { session, .. } => Some(format!("save {session}")),
            _ => None,
        },
        Request::Workspace => Some("workspace".into()),
        _ => None,
    }
}

/// A host built before `NewWorktree` can't read the request at all.
pub(crate) fn worktree_refusal(error: io::Error) -> io::Error {
    if error
        .to_string()
        .starts_with("unsupported or invalid request")
    {
        io::Error::other(t!("后台版本太旧，建不了 worktree；重启后台后再试"))
    } else {
        error
    }
}

#[cfg(test)]
mod git_review_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_an_unsupported_git_review_retries_as_the_old_read_only_request() {
        let request = Request::GitReview {
            terminal: "pane-1".to_owned(),
        };
        let mut calls = Vec::new();
        let old = "unsupported or invalid request: unknown variant `GitReview`";
        let answer = read_compatible(&request, |ask| {
            calls.push(serde_json::to_value(ask).unwrap());
            if matches!(ask, Request::GitReview { .. }) {
                Err(io::Error::other(old))
            } else {
                Ok(Reply::GitChanges(None))
            }
        })
        .unwrap();
        assert_eq!(
            (calls, serde_json::to_value(answer).unwrap()),
            (
                vec![
                    json!({"GitReview":{"terminal":"pane-1"}}),
                    json!({"GitChanges":{"terminal":"pane-1"}})
                ],
                json!({"GitChanges":null})
            )
        );

        let scenarios = [
            (
                request,
                "input unavailable",
                json!({"GitReview":{"terminal":"pane-1"}}),
            ),
            (
                Request::Revert(revert::Action::Undo("one".into())),
                old,
                json!({"Revert":{"Undo":"one"}}),
            ),
        ];
        for (request, error, expected) in scenarios {
            let mut calls = Vec::new();
            let result = read_compatible(&request, |ask| {
                calls.push(serde_json::to_value(ask).unwrap());
                Err(io::Error::other(error))
            });
            assert_eq!(
                (calls, result.unwrap_err().to_string()),
                (vec![expected], error.to_owned())
            );
        }
    }
}
