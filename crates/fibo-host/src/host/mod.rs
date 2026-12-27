use crate::{pty, store::Store};
use fibo_core::{
    content::Content,
    model::*,
    protocol::*,
    terminal::{CellPixels, Vt},
};
use fibo_platform::terminal as term;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{sync_channel, SyncSender},
    Arc, Mutex,
};
use std::thread;
use std::time::{Duration, Instant};

mod agent_exit;
mod agent_run;
mod approval;
mod archive;
mod association;
mod awake;
mod background_jobs;
mod brief;
mod client;
mod events;
mod exit_log;
mod found_shells;
mod headless_fit;
mod history_reader;
mod http_ask;
mod input;
mod launch_gate;
mod launch_probe;
mod live;
mod lock;
mod manager;
mod overlay;
pub(crate) mod remote;
mod report_back;
mod runtime;
mod scheduled;
mod screen_match;
mod shell_watch;
mod slow;
mod snapshot;
mod start_dir;
mod startup_cards;
mod status;
mod status_log;
mod wait;
mod wait_log;
mod worker_health;
use association::*;
use client::*;
use input::Input;
use live::*;
use lock::lock;
use runtime::serve_runtime;
use status::*;
use worker_health::WorkerHealth;
type Shared = Arc<Mutex<Host>>;
type LiveTerminal = Arc<Mutex<Live>>;
/// Captured at startup: rebuilding the binary later must not hide that this host is old.
/// With what is off about how it was started: the window offers to start it again.
static BUILD: std::sync::LazyLock<fibo_core::protocol::Build> =
    std::sync::LazyLock::new(|| fibo_core::protocol::Build {
        launch: fibo_core::launch::of_host(),
        ..fibo_core::protocol::Build::current()
    });
struct Host {
    /// Keeps phones on a relay; None until the host has started it.
    remote: Option<Arc<remote::Supervisor>>,
    store: Store,
    launch: Option<launch_gate::Pending>,
    workspace: Workspace,
    terminals: HashMap<String, LiveTerminal>,
    /// Per-terminal capability tokens authenticating `Request::Hook` when PID ancestry is gone.
    terminal_tokens: HashMap<String, String>,
    /// Terminals whose tab or pane was closed, let go of once they have ended.
    closed: HashMap<String, Arc<Closing>>,
    instance: String,
    index: crate::log_index::Index,
    /// Its own connection to the same index, for reading every known transcript without
    /// holding the host lock (34k rows on a long-used install).
    transcripts: Arc<Mutex<crate::log_index::Index>>,
    recognition: RecognitionStatus,
    log_events: Option<fibo_platform::file_watch::Notifier>,
    /// Transcript roots after plugins changed, for the log subscription to restart with.
    new_roots: Option<Vec<(Agent, std::path::PathBuf)>>,
    recognition_subscribers: HashMap<u64, Subscriber>,
    /// `fibo events` connections, and what they were last told.
    event_subscribers: HashMap<u64, events::EventSubscriber>,
    events: events::Tracker,
    status_log: status_log::StatusLog,
    exits: Option<fibo_platform::exit_watch::ExitWatch>,
    terminal_pids: HashMap<u32, (String, LiveTerminal)>,
    agent_pids: HashMap<u32, agent_run::AgentProcess>,
    /// Agent processes no evidence has tied to a conversation yet: their terminal and CLI.
    unbound_pids: HashMap<u32, (String, Agent)>,
    /// Logs of conversations whose pane just ended. Another pane may be showing one
    /// (`codex resume` there), however long ago its last prompt: compare screens once.
    released_logs: std::collections::HashSet<String>,
    /// Agent processes that save no transcript, so their hint goes when they exit.
    unrecorded_pids: HashMap<u32, String>,
    /// Recent Enter presses per terminal, seconds since the epoch: evidence for which
    /// pane a shared-daemon Codex prompt came from.
    submits: HashMap<String, std::collections::VecDeque<u64>>,
    input_probes: std::collections::HashSet<String>,
    /// The CLIs this host started resuming a conversation, by pid: one that exits untied ends
    /// its terminal's start (`launch_probe::cli_exited`).
    started_clis: HashMap<u32, launch_probe::StartedCli>,
    deadlines: Option<SyncSender<()>>,
    /// Reaped or drained terminals whose latest exit state could not be written.
    pending_terminal_exits: std::collections::HashSet<String>,
    pending_agent_exits: agent_exit::PendingExits,
    /// This host behind its lock, for work started from inside a commit.
    myself: std::sync::Weak<Mutex<Host>>,
    /// Terminal -> what its last quiet screen showed: the question and the rule that read
    /// it, or why none did. Live fallback only: never stored, cleared by the user's input;
    /// only a question appearing or going away is a new revision.
    /// Terminal -> what its CLI's own API says it asks.
    http_asks: HashMap<String, http_ask::ScopedAsk>,
    screen_waits: HashMap<String, crate::screen_rules::Explained>,
    waits: HashMap<String, wait::Wait>,
    /// Terminal -> when the user last answered what its screen asked. A quiet-screen read
    /// taken before then saw the question still drawn and must not bring it back.
    screen_answered: HashMap<String, std::time::Instant>,
    /// Terminal -> the conversation whose title spins there and since when (seconds since
    /// the epoch). Live evidence only, like `screen_waits`: never stored.
    title_busy: HashMap<String, BusyCue>,
    /// The same read off the screen's ticking working line, for CLIs whose title is off.
    screen_busy: HashMap<String, BusyCue>,
    /// Session -> last `claude agents --json` run for it, the per-session rate limit.
    reconciled: HashMap<String, Instant>,
    /// What the plugins' hooks last heard, so each state change reaches them once.
    hooks: crate::plugin_hooks::Hooks,
    /// `fibo run`'s children and the reports waiting for their parents.
    report_back: report_back::ReportBack,
    /// Which background shells of stopped turns are jobs the agent waits for.
    shell_watch: shell_watch::ShellWatch,
    /// Sends what the user ticked to go out later (`Workspace::scheduled`).
    scheduler: scheduled::Scheduler,
    /// Wakes what keeps this computer awake (`Settings::keep_awake`).
    keeper: awake::Keeper,
}
struct BusyCue {
    session: String,
    since: u64,
    seen_end: Option<(u64, String)>,
}
impl BusyCue {
    fn new(session: &str, since: u64, previous: Option<&Content>) -> Self {
        Self {
            session: session.into(),
            since,
            seen_end: previous
                .and_then(Content::ended_turn)
                .map(|(at, key)| (at, key.to_owned())),
        }
    }

    fn after(&self, ended: Option<(u64, &str)>) -> bool {
        ended.is_none_or(|(at, key)| {
            self.since > at
                || (self.since == at
                    && self
                        .seen_end
                        .as_ref()
                        .is_some_and(|(t, k)| *t == at && k == key))
        })
    }
}

/// Records which conversation a live cue says is running on `terminal`, since when;
/// whether that changed. Only a turn starting or stopping is news.
fn cue(
    cues: &mut HashMap<String, BusyCue>,
    terminal: &str,
    busy: Option<&str>,
    workspace: &Workspace,
) -> bool {
    if cues.get(terminal).map(|cue| cue.session.as_str()) == busy {
        return false;
    }
    match busy {
        Some(id) => cues.insert(
            terminal.into(),
            BusyCue::new(
                id,
                fibo_core::content::now(),
                workspace.content.get(id).map(Arc::as_ref),
            ),
        ),
        None => cues.remove(terminal),
    };
    true
}
fn geometry(cols: u16, rows: u16) -> io::Result<()> {
    if !(2..=400).contains(&cols) || !(1..=200).contains(&rows) {
        return Err(io::Error::other("terminal size outside 2..400 × 1..200"));
    }
    Ok(())
}
impl Host {
    /// Asks the CLIs off the lock (`claude agents --json`, Codex `thread/read`) and applies the
    /// result. Returns when to look again for sessions held back by the rate limit.
    /// Current sessions showing a dialog projected from one of their subagents.
    fn child_dialogs(&self) -> Vec<AgentSession> {
        let w = &self.workspace;
        let now = fibo_core::content::now();
        let projected = |s: &&AgentSession| {
            fibo_core::status::of(w, s, now) == fibo_core::status::Status::Waiting
                && w.content
                    .get(&s.id)
                    .is_some_and(|c| c.signal == crate::content::CHILD_SIGNAL)
        };
        w.agent_sessions
            .iter()
            .map(|s| &**s)
            .filter(|s| s.current)
            .filter(projected)
            .cloned()
            .collect()
    }
    fn reconcile(&mut self, shared: &Shared, sessions: Vec<AgentSession>) -> Option<Instant> {
        let now = Instant::now();
        self.reconciled.retain(|_, at| now < *at + RECONCILE_EVERY);
        let mut later = None;
        let mut due = Vec::new();
        for s in sessions {
            match self.reconciled.get(&s.id) {
                Some(at) if now < *at + RECONCILE_EVERY => {
                    let next = *at + RECONCILE_EVERY;
                    later = Some(later.map_or(next, |l: Instant| l.min(next)));
                }
                _ => {
                    let pid = self.cli_pid(&s);
                    self.reconciled.insert(s.id.clone(), now);
                    due.push((s, pid));
                }
            }
        }
        if due.is_empty() {
            return later;
        }
        let Ok(index) = self.index.forker() else {
            return later;
        };
        let shared = shared.clone();
        std::thread::spawn(move || {
            if let Err(e) = index
                .open()
                .and_then(|index| apply_official(&shared, &index, &due))
            {
                log::warn!("official status unavailable: {e}");
            }
        });
        later
    }
    /// Phones on a relay changed: show the app.
    fn apply_remote(&mut self, status: RemoteStatus) -> io::Result<()> {
        if status != self.recognition.remote {
            self.recognition.remote = status;
            self.publish_status()?;
        }
        Ok(())
    }
    fn publish_status(&mut self) -> io::Result<()> {
        self.recognition.workspace_revision = self.workspace.revision;
        let payload = Arc::new(
            serde_json::to_vec(&Reply::Recognition(recognition_status(self)))
                .map_err(io::Error::other)?,
        );
        status::offer_recognition(self, payload);
        self.poke_keeper();
        Ok(())
    }
    fn observe_processes(
        &mut self,
        processes: &[crate::recognition::Process],
        files: &HashMap<u32, Vec<String>>,
    ) -> io::Result<()> {
        let mut rebound = false;
        let old_seen = (
            self.recognition.terminal_hints.clone(),
            self.recognition.terminal_notes.clone(),
            self.recognition.terminal_agents.clone(),
        );
        self.recognition.terminal_hints.clear();
        self.recognition.terminal_notes.clear();
        self.recognition.terminal_agents.clear();
        for process in processes.iter().filter(|p| p.runtime.is_some()) {
            let Some(terminal) =
                crate::recognition::terminal_for_process(process.pid, processes, &self.workspace)
            else {
                continue;
            };
            if let Some(session) = self
                .workspace
                .current_agent(&terminal)
                .filter(|s| Some(s.runtime) == process.runtime)
            {
                if process.cli_session_id.as_deref() != Some(&session.cli_session_id)
                    && !files
                        .get(&process.pid)
                        .is_some_and(|paths| paths.contains(&session.transcript))
                    && !crate::recognition::only_cli_of_screen_bound(
                        session,
                        process,
                        processes,
                        &self.workspace,
                    )
                {
                    continue;
                }
                let id = session.id.clone();
                if self.bind_process(process.pid, &terminal, &id) {
                    rebound = true;
                    if let Some(exits) = &self.exits {
                        match exits.watch(process.pid) {
                            Ok(true) => (),
                            Ok(false) => self.agent_exited(process.pid)?,
                            Err(e) => {
                                self.agent_pids.remove(&process.pid);
                                self.bump_overlay_revision()?;
                                return Err(e);
                            }
                        }
                    }
                }
            } else if let Some(runtime) = process.runtime {
                let adapter = crate::agents::adapter(runtime);
                let pending = adapter.pending(process, processes);
                // A CLI exists before its first transcript or explanatory note.
                if !matches!(pending, crate::agents::Pending::Wait) {
                    self.recognition
                        .terminal_agents
                        .insert(terminal.clone(), runtime);
                }
                let watch = match pending {
                    crate::agents::Pending::Wait => false,
                    crate::agents::Pending::Unrecorded(hint) => {
                        self.hint(&terminal, hint);
                        if let std::collections::hash_map::Entry::Vacant(entry) =
                            self.unrecorded_pids.entry(process.pid)
                        {
                            entry.insert(terminal);
                            true
                        } else {
                            false
                        }
                    }
                    // Unbound, whatever the CLI: screen association and hooks get their
                    // chance. The terminal says so unless the adapter reads a state from
                    // the title instead, or has nothing to say yet.
                    pending @ (crate::agents::Pending::Unbound { .. }
                    | crate::agents::Pending::Quiet) => {
                        if let crate::agents::Pending::Unbound { title_status: true } = pending {
                            let title = match self.terminals.get(&terminal) {
                                Some(live) => lock(live)?.title.clone(),
                                None => String::new(),
                            };
                            if let Some(hint) = adapter.title_status(&title) {
                                self.hint(&terminal, hint);
                            }
                        } else if pending
                            == (crate::agents::Pending::Unbound {
                                title_status: false,
                            })
                        {
                            self.hint(&terminal, crate::agents::unbound_hint(runtime));
                        }
                        if let std::collections::hash_map::Entry::Vacant(entry) =
                            self.unbound_pids.entry(process.pid)
                        {
                            entry.insert((terminal, runtime));
                            true
                        } else {
                            false
                        }
                    }
                };
                if watch {
                    if let Some(exits) = &self.exits {
                        if !exits.watch(process.pid)? {
                            self.agent_exited(process.pid)?;
                        }
                    }
                }
            }
        }
        if rebound {
            self.bump_overlay_revision()?;
        } else if old_seen
            != (
                self.recognition.terminal_hints.clone(),
                self.recognition.terminal_notes.clone(),
                self.recognition.terminal_agents.clone(),
            )
        {
            self.publish_status()?;
        }
        Ok(())
    }
    /// Every tab names itself from its program's title, front or not. An unbound Agent
    /// whose adapter reads state from the title also paints it into its note.
    /// Commands the shell in `terminal` marked finished: the last one goes to the app (for
    /// pane decorations), each one to the hooks and event subscribers that listen for them.
    /// No title: shells title the terminal with the running command, which may hold a secret.
    fn commands_finished(
        &mut self,
        terminal: &str,
        pwd: Option<String>,
        mut finished: Vec<crate::command_marks::Finished>,
    ) {
        use fibo_core::hook::{Event, Payload};
        // The command the terminal was opened for ended: kept on disk, not one of the
        // shell's commands for the pane, the plugins or `fibo events`.
        for f in finished.iter().filter(|f| f.launch) {
            self.launch_exited(terminal, f.exit);
        }
        finished.retain(|f| !f.launch);
        if finished.is_empty() {
            return;
        }
        // Whoever runs a command there knows by now that the Agent did not come up.
        self.clear_launch_notice(terminal);
        let placed = self.workspace.terminals.iter().find(|t| t.id == terminal);
        let space = placed
            .and_then(|t| self.workspace.spaces.iter().find(|p| p.id == t.space))
            .map(|p| p.name.clone());
        let cwd = pwd
            .or_else(|| placed.map(|t| t.cwd.clone()))
            .unwrap_or_default();
        if let Some(f) = finished.last() {
            let last = fibo_core::protocol::LastCommand {
                exit: f.exit,
                took_ms: u64::try_from(f.took.as_millis()).unwrap_or(u64::MAX),
            };
            if self
                .recognition
                .terminal_commands
                .insert(terminal.into(), last)
                != Some(last)
            {
                if let Err(e) = self.publish_status() {
                    log::warn!("terminal {terminal}: last command: {e}");
                }
            }
        }
        // One frame per read of output, however many commands it finished.
        let mut notices = vec![];
        for f in finished {
            let payload = Payload {
                event: match f.exit {
                    Some(code) if code != 0 => Event::CommandFailed,
                    _ => Event::CommandDone,
                },
                session: String::new(),
                agent: String::new(),
                title: String::new(),
                cwd: cwd.clone(),
                space: space.clone(),
                detail: String::new(),
                at: fibo_core::content::now(),
                terminal: Some(terminal.into()),
                exit_code: f.exit,
                duration_ms: Some(u64::try_from(f.took.as_millis()).unwrap_or(u64::MAX)),
            };
            if !self.event_subscribers.is_empty() {
                notices.push(payload.clone().into());
            }
            // Scripts subscribed above still hear it; a plugin may notify you.
            if !self.workspace.terminal_quiet(terminal) {
                crate::plugin_hooks::command(payload);
            }
        }
        self.send_events(notices);
    }
    /// The program in `terminal` reported its status, or its report ended. Viewers get
    /// it with the recognition status; a terminal with a live conversation also gets a
    /// new revision, since the report outranks the log in the snapshot.
    fn program_said(
        &mut self,
        terminal: &str,
        said: Option<crate::program_status::Said>,
    ) -> io::Result<()> {
        let before = self.recognition.terminal_reports.get(terminal);
        let next = said.map(|s| {
            let since = before
                .filter(|b| b.state == s.state)
                .map_or_else(fibo_core::content::now, |b| b.since);
            s.report(since)
        });
        if before == next.as_ref() {
            return Ok(());
        }
        let turn_changed = before.map(|b| (&b.state, b.child_pending))
            != next.as_ref().map(|n| (&n.state, n.child_pending));
        let resuming = before.is_some();
        let state_changed = before.map(|r| &r.state) != next.as_ref().map(|r| &r.state);
        match next {
            Some(next) => self
                .recognition
                .terminal_reports
                .insert(terminal.into(), next),
            None => self.recognition.terminal_reports.remove(terminal),
        };
        if state_changed {
            self.program_wait(terminal, resuming);
        }
        if turn_changed && self.workspace.current_agent(terminal).is_some() {
            // Nothing to store; a new revision makes clients fetch the overlaid snapshot.
            self.bump_overlay_revision()
        } else {
            self.publish_status()
        }
    }
    /// The shell in `terminal` reported a new folder (OSC 7): `fibo list`, the tab's
    /// tooltip and the shell a restart reopens all go where it went.
    fn shell_moved(&mut self, terminal: &str, dir: String) -> io::Result<()> {
        let at = self
            .workspace
            .terminals
            .iter()
            .position(|t| t.id == terminal);
        let Some(at) = at.filter(|&i| self.workspace.terminals[i].cwd != dir) else {
            return Ok(());
        };
        if !Path::new(&dir).is_dir() {
            return Ok(());
        }
        let mut next = self.workspace.clone();
        next.terminals[at].cwd = dir;
        self.commit(next)
    }
    fn title_changed(&mut self, terminal: &str, title: &str) -> io::Result<()> {
        let shown = fibo_core::terminal::shown_title(title);
        let mut changed = self.recognition.terminal_titles.get(terminal) != shown.as_ref();
        match shown {
            Some(shown) => self
                .recognition
                .terminal_titles
                .insert(terminal.into(), shown),
            None => self.recognition.terminal_titles.remove(terminal),
        };
        let runtime = self
            .unbound_pids
            .values()
            .find(|(t, _)| t == terminal)
            .map(|(_, runtime)| *runtime);
        if let Some(runtime) =
            runtime.filter(|_| self.recognition.terminal_hints.contains_key(terminal))
        {
            if let Some(hint) = crate::agents::adapter(runtime).title_status(title) {
                changed |= self.hint(terminal, hint);
            }
        }
        // Checked on every title change, but only a turn starting or stopping is news.
        let busy = self.workspace.current_agent(terminal).and_then(|s| {
            crate::agents::adapter(s.runtime)
                .title_busy(title)
                .filter(|busy| *busy)
                .map(|_| s.id.as_str())
        });
        if cue(&mut self.title_busy, terminal, busy, &self.workspace) {
            // Nothing to store; a new revision makes clients fetch the overlaid snapshot.
            self.bump_overlay_revision()?;
        } else if changed {
            self.publish_status()?;
        }
        Ok(())
    }
    /// What the bottom of a bound terminal's screen says about its turn; see `title_changed`.
    fn screen_busy(&mut self, terminal: &str, tail: &str) -> io::Result<()> {
        // A prompt answered into a running turn: its working line ticks every second, so the
        // quiet-screen read never comes and the prompt stayed waiting for the whole turn
        // (16-37 s, v0.1.4 RC1). Only a terminal that asked is read again.
        // A redraw can clear the display in one chunk and paint the cursor in
        // the next. Only the settled read in status treats a blank as gone.
        if self.recognition.asks_first(terminal) && !tail.trim().is_empty() {
            self.read_first_asks(terminal, tail)?;
        }
        let busy = self.workspace.current_agent(terminal).and_then(|s| {
            crate::agents::adapter(s.runtime)
                .screen_busy(tail)
                .filter(|busy| *busy)
                .map(|_| s.id.as_str())
        });
        if cue(&mut self.screen_busy, terminal, busy, &self.workspace) {
            self.bump_overlay_revision()?;
        }
        Ok(())
    }
    /// Sets a terminal's hint and note together; whether either changed.
    fn hint(&mut self, terminal: &str, hint: crate::agents::Hint) -> bool {
        let changed = self.recognition.terminal_hints.get(terminal) != Some(&hint.text)
            || self.recognition.terminal_notes.get(terminal) != Some(&hint.note);
        self.recognition
            .terminal_hints
            .insert(terminal.into(), hint.text);
        self.recognition
            .terminal_notes
            .insert(terminal.into(), hint.note);
        changed
    }
    fn unhint(&mut self, terminal: &str) {
        self.recognition.terminal_hints.remove(terminal);
        self.recognition.terminal_notes.remove(terminal);
        self.recognition.terminal_agents.remove(terminal);
    }
    /// Types the reports `fibo run`'s children left for starters that are idle now.
    /// Off this thread: typing takes the host lock, which a commit holds.
    fn deliver_reports(&mut self, w: &Workspace) {
        let Some(shared) = self.myself.upgrade() else {
            return;
        };
        let revision = w.revision;
        for delivery in self.report_back.plan(w) {
            let shared = Arc::clone(&shared);
            thread::spawn(move || {
                let result = client::send_report(
                    &shared,
                    delivery.terminal(),
                    delivery.text(),
                    &delivery.target,
                );
                // Nothing says when those words are sent or taken back: look again soon.
                let held = result.as_ref().is_err_and(client::draft::held);
                if held {
                    thread::sleep(report_back::DRAFT_AGAIN);
                }
                if let Ok(mut host) = lock(&shared) {
                    let changed = held || host.workspace.revision != revision;
                    let unsent = result.as_ref().is_err_and(client::not_typed_error);
                    host.report_back.finish(delivery, result);
                    if unsent && changed {
                        // A parent that became ready while the attempt was in flight
                        // may have no further updates to wake the queue.
                        let current = host.snapshot();
                        host.deliver_reports(&current);
                    }
                }
            });
        }
    }
    fn commit(&mut self, next: Workspace) -> io::Result<()> {
        self.commit_applying(next, None)
    }
    /// `commit`, recording `applied` as applied in the transaction that saves `next`.
    fn commit_applying(
        &mut self,
        mut next: Workspace,
        applied: Option<crate::store::AppliedRequest<'_>>,
    ) -> io::Result<()> {
        next.revision = self.workspace.revision + 1;
        // A nested CLI can bind before the distinct process we started has exited.
        launch_probe::settle_starts(self, &mut next);
        self.readopt_archived(&mut next)?;
        if let Err(error) = self.store.save_applying(&self.workspace, &next, applied) {
            let message = error.to_string();
            if self.recognition.workspace_write_error.as_ref() != Some(&message) {
                self.recognition.workspace_write_error = Some(message);
                let _ = self.publish_status();
            }
            return Err(error);
        }
        self.recognition.workspace_write_error = None;
        // Terminals that just got their Agent conversation. The quiet-screen check after
        // the last output skipped them while unbound; a dialog drawn before binding (an
        // Agent that starts on an approval, or a slow identification under load) would
        // otherwise never be seen, since the screen stays still. A permission
        // can also gain its turn ID without another change to the menu.
        let (was, is) = (self.workspace.current_agents(), next.current_agents());
        let bound: Vec<String> = (next.agent_sessions.iter())
            .filter(|s| s.current)
            .filter_map(|s| s.terminal.clone())
            .filter(|t| {
                was.get(t.as_str()).map(|s| &s.id) != is.get(t.as_str()).map(|s| &s.id)
                    || self.permission_gained_turn(t, &next)
            })
            .collect();
        let hooked = !fibo_core::hook::all().is_empty();
        if hooked && !self.hooks.seeded() {
            // The state before the first change is where hooks start listening.
            let before = self.snapshot();
            self.hooks.changes(&before);
        }
        // A binding that left must not silently become current again (A → B → A).
        self.agent_pids.retain(|_, p| {
            is.get(p.terminal.as_str())
                .is_some_and(|s| s.id == p.session)
        });
        for (terminal, old) in was {
            if is.get(terminal).is_none_or(|s| s.id != old.id) {
                self.waits.remove(terminal);
                self.screen_waits.remove(terminal);
                self.http_asks.remove(terminal);
            }
        }
        self.note_bound_resumes(&bound, &is);
        self.log_waits(&next, &is);
        // Reopening a pane supersedes its close, including any armed grace timer.
        self.closed.retain(|id, closing| {
            let unplaced = next.terminal_tab(id).is_none();
            if !unplaced {
                closing.cancel();
            }
            unplaced
        });
        let refit = headless_fit::changed(&self.workspace, &next);
        self.workspace = next;
        headless_fit::fit_all(self, &refit);
        self.observe_snapshot(hooked);
        for id in bound {
            let (Some(shared), Some(terminal)) =
                (self.myself.upgrade(), self.terminals.get(&id).cloned())
            else {
                continue;
            };
            thread::spawn(move || {
                let mut at = Instant::now() + SCREEN_QUIET;
                loop {
                    thread::sleep(at.saturating_duration_since(Instant::now()));
                    match check_screen_wait(&terminal, &shared, &id) {
                        Ok(Some(next)) => at = next,
                        Ok(None) => break,
                        Err(e) => {
                            log::warn!("screen check after binding {id}: {e}");
                            break;
                        }
                    }
                }
            });
        }
        if let Some(tx) = &self.deadlines {
            let _ = tx.try_send(());
        }
        self.shell_watch.poke();
        self.scheduler.poke(&self.workspace);
        self.publish_status()?;
        Ok(())
    }
}
pub fn serve(root: &Path) -> io::Result<()> {
    serve_with_roots(root, crate::recognition::roots()?)
}
/// Explicit roots keep fixture execution independent of the user's CLI history.
pub fn serve_with_roots(root: &Path, roots: Vec<(Agent, std::path::PathBuf)>) -> io::Result<()> {
    serve_with_options(root, roots, 7)
}
pub fn serve_with_options(
    root: &Path,
    roots: Vec<(Agent, std::path::PathBuf)>,
    recent_days: u64,
) -> io::Result<()> {
    crate::store::backup::before_build(root, &BUILD.digest);
    serve_runtime(root, roots, recent_days, false, None)
}
/// Starts by taking every running terminal over from the host already serving `root`,
/// which then exits; its shells and Agents keep running under this host.
/// Window replacements name the selected instance. A bare CLI takeover names only the runtime.
pub fn serve_taking_over(
    root: &Path,
    roots: Vec<(Agent, std::path::PathBuf)>,
    recent_days: u64,
    expected: Option<&str>,
) -> io::Result<()> {
    crate::store::backup::before_build(root, &BUILD.digest);
    serve_runtime(root, roots, recent_days, true, expected)
}

/// This machine's name, as the shell's $HOST spells it in OSC 7 reports.
fn hostname() -> String {
    fibo_platform::system::host_name()
}

#[cfg(test)]
mod brief_tests;
#[cfg(test)]
mod clone_bench_tests;
#[cfg(test)]
mod commit_bench_tests;
#[cfg(test)]
mod recognition_tests;
#[cfg(test)]
mod remote_tests;
#[cfg(test)]
mod shared_rows_tests;
#[cfg(test)]
mod slow_reader_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod unread_log_tests;
