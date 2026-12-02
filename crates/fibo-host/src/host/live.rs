//! Live PTYs and their viewers: the read pump, frame fan-out to subscribers, attach,
//! resize and exit reaping.
use super::*;
use fibo_platform::local;

pub(super) type Frame = (u8, Arc<Vec<u8>>);
/// Input read off a viewer's socket but not yet written to the PTY; past this it is refused.
const INBOX_LIMIT: usize = 4 << 20;
pub(super) struct Subscriber {
    pub(super) tx: SyncSender<Frame>,
    pub(super) socket: local::Stream,
    /// Frames were dropped because this viewer fell behind; its writer sends a fresh
    /// snapshot once it catches up instead of the connection being cut.
    pub(super) lagged: Arc<AtomicBool>,
}
impl Subscriber {
    /// Queues a frame. A full queue marks the viewer lagged and keeps it; only a viewer
    /// that has gone away is dropped.
    pub(super) fn offer(&self, frame: Frame) -> bool {
        match self.tx.try_send(frame) {
            Ok(()) => true,
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                self.lagged.store(true, Ordering::Release);
                true
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                let _ = self.socket.shutdown(std::net::Shutdown::Both);
                false
            }
        }
    }
}
pub(super) struct Live {
    pub(super) vt: Vt,
    pub(super) master: term::Master,
    /// Where typing goes; see `input`. Never `master.write` under this terminal's lock.
    pub(super) input: Input,
    pub(super) cols: u16,
    pub(super) rows: u16,
    pub(super) pid: u32,
    pub(super) owner: Option<u64>,
    pub(super) subscribers: HashMap<u64, Subscriber>,
    /// Subscribers that only look (`Attach { watch }`): never the writer.
    pub(super) watchers: std::collections::HashSet<u64>,
    pub(super) exited: bool,
    pub(super) drained: bool,
    /// The last STATUS sent, replayed to a viewer that missed it while lagging.
    pub(super) status: Option<Arc<Vec<u8>>>,
    pub(super) exit_code: Option<i32>,
    pub(super) title: String,
    pub(super) cell: CellPixels,
    /// Last keystrokes sent here; a menu the user just opened is not the agent asking.
    pub(super) input_at: Option<std::time::Instant>,
    /// The shell's command marks.
    pub(super) marks: crate::command_marks::Marks,
    /// What the program says about itself (OSC 7501).
    pub(super) reports: crate::program_status::Scanner,
    /// The shell's last OSC 7 report as sent; a new one is a `cd` the host records.
    pub(super) pwd: String,
}
impl Live {
    // Event-driven handoff. No heartbeat or global process scan is needed.
    pub(super) fn reconcile_owner(&mut self) {
        self.subscribers.retain(|_, s| s.socket.is_open());
        self.watchers.retain(|id| self.subscribers.contains_key(id));
        if self
            .owner
            .is_none_or(|id| !self.subscribers.contains_key(&id))
        {
            self.owner = self.next_owner();
        }
        loop {
            let owner = self.owner;
            self.subscribers.retain(|id, s| {
                let writable = Some(*id) == owner && !self.exited;
                s.offer((WRITABLE, Arc::new(writable_frame(writable))))
            });
            if self
                .owner
                .is_some_and(|id| !self.subscribers.contains_key(&id))
            {
                self.owner = self.next_owner();
            } else {
                break;
            }
        }
    }
    /// The longest-attached viewer that may write; a watcher never does.
    fn next_owner(&self) -> Option<u64> {
        self.subscribers
            .keys()
            .filter(|id| !self.watchers.contains(id))
            .min()
            .copied()
    }
    pub(super) fn broadcast(&mut self, kind: u8, bytes: Vec<u8>) {
        let bytes = Arc::new(bytes);
        if kind == STATUS {
            self.status = Some(Arc::clone(&bytes));
        }
        self.subscribers
            .retain(|_, subscriber| subscriber.offer((kind, Arc::clone(&bytes))));
    }
}

/// Largest send buffer asked for while a snapshot goes out.
const SNAPSHOT_SEND_BUFFER: usize = 4 * 1024 * 1024;
/// Widens the connection's send buffer so a snapshot crosses in a few turns rather than
/// one per 8 KiB: with the machine busy (load 400 on 16 cores, 11-19) each turn waited for
/// a CPU and a 1 MB screen took 2 seconds to reach the window, which showed nothing
/// meanwhile. Returns the size to go back to once it is sent, so a viewer that stops
/// reading is still found out by its queue, not hidden behind megabytes of kernel buffer.
fn widen_for(writer: &local::Stream, snapshot: usize) -> Option<usize> {
    let usual = writer.send_buffer().ok()?;
    let wanted = (snapshot + 64 * 1024).min(SNAPSHOT_SEND_BUFFER);
    (wanted > usual && writer.set_send_buffer(wanted).is_ok()).then_some(usual)
}

pub(super) fn writable_frame(writable: bool) -> Vec<u8> {
    if writable {
        b"true".to_vec()
    } else {
        b"false".to_vec()
    }
}
/// Everything a viewer that fell behind needs to be current again, taken under the
/// terminal lock with its stale queue emptied: those frames are already in the snapshot.
pub(super) fn resync(
    terminal: &LiveTerminal,
    connection: u64,
    rx: &std::sync::mpsc::Receiver<Frame>,
) -> io::Result<Vec<Frame>> {
    let mut live = lock(terminal)?;
    while rx.try_recv().is_ok() {}
    if let Some(s) = live.subscribers.get(&connection) {
        s.lagged.store(false, Ordering::Release);
    }
    let snapshot = live.vt.snapshot()?;
    let mut frames: Vec<Frame> = snapshot
        .chunks(MAX_FRAME - 1)
        .map(|c| (SNAPSHOT, Arc::new(c.to_vec())))
        .collect();
    frames.push((READY, Arc::new(vec![])));
    let writable = live.owner == Some(connection) && !live.exited;
    frames.push((WRITABLE, Arc::new(writable_frame(writable))));
    if let Some(status) = &live.status {
        frames.push((STATUS, Arc::clone(status)));
    }
    Ok(frames)
}

/// Hang up one terminal, as closing a terminal window does: SIGHUP to the shell's
/// process group and to its foreground job's. An interactive zsh ignores SIGTERM and
/// runs an Agent in a group of its own, so SIGTERM to the shell's group alone ended
/// neither. A terminal that already ended is left alone. Whatever ignores the hangup is
/// killed after `HANGUP_GRACE`: the tab is gone, so nothing could stop it later.
pub(super) fn stop_terminal(terminal: &LiveTerminal) -> io::Result<()> {
    stop_terminal_with(terminal, fibo_platform::process::hang_up_group)
}
fn stop_terminal_with(
    terminal: &LiveTerminal,
    hang_up: impl Fn(i32) -> io::Result<()>,
) -> io::Result<()> {
    let live = lock(terminal)?;
    if live.exited && live.drained {
        return Ok(());
    }
    let shell = live.pid as i32;
    let foreground = live.master.foreground_group().filter(|&g| g != shell);
    drop(live);
    // Only this terminal's own process groups, never a name-based kill.
    let groups: Vec<_> = std::iter::once(shell)
        .chain(foreground)
        .map(|group| {
            let members: Vec<_> = fibo_platform::process::group_members(group)
                .into_iter()
                .filter_map(|pid| fibo_platform::inspect::started_micros(pid).map(|at| (pid, at)))
                .collect();
            (group, members)
        })
        .collect();
    let mut error = None;
    for (group, _) in &groups {
        if let Err(e) = hang_up(*group) {
            error.get_or_insert(e);
        }
    }
    let weak = Arc::downgrade(terminal);
    thread::spawn(move || {
        thread::sleep(HANGUP_GRACE);
        let terminal = weak.upgrade();
        let live = terminal.as_ref().and_then(|terminal| lock(terminal).ok());
        for (group, members) in &groups {
            // HUP can end the leader and detach the PTY while a child survives. Any
            // original member still in the group identifies it, without trusting a reused PID.
            let same_group = has_original_member(*group, members);
            let still_attached = live.as_ref().is_some_and(|live| {
                (*group == shell && !live.exited) || Some(*group) == live.master.foreground_group()
            });
            let still_ours = same_group || still_attached;
            if !still_ours {
                continue;
            }
            if let Err(e) = fibo_platform::process::kill_group(*group) {
                eprintln!("kill closed terminal's group {group}: {e}");
            }
        }
    });
    error.map_or(Ok(()), Err)
}

fn has_original_member(group: i32, members: &[(u32, u64)]) -> bool {
    fibo_platform::process::group_members(group)
        .into_iter()
        .any(|pid| {
            members.iter().any(|&(original, at)| {
                pid == original && fibo_platform::inspect::started_micros(pid) == Some(at)
            })
        })
}

/// Long enough for an Agent to save its conversation on hangup.
const HANGUP_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

fn record_exit(shared: &Shared, terminal: &LiveTerminal, id: &str) -> io::Result<()> {
    let mut host = lock(shared)?;
    if !host
        .terminals
        .get(id)
        .is_some_and(|current| Arc::ptr_eq(current, terminal))
    {
        return Ok(());
    }
    match persist_exit(&mut host, terminal, id) {
        Ok(()) => {
            host.pending_terminal_exits.remove(id);
            Ok(())
        }
        Err(e) => {
            // Each PTY has just two exit notifications. Leave one retry per terminal,
            // whether its process or its output reader finished first.
            if host.pending_terminal_exits.insert(id.to_owned()) {
                if let Some(tx) = &host.deadlines {
                    let _ = tx.try_send(());
                }
            }
            Err(e)
        }
    }
}

pub(super) fn retry_terminal_exits(host: &mut Host) -> io::Result<()> {
    let mut pending = std::mem::take(&mut host.pending_terminal_exits);
    let mut failed = None;
    pending.retain(|id| {
        let Some(terminal) = host.terminals.get(id).cloned() else {
            return false;
        };
        match persist_exit(host, &terminal, id) {
            Ok(()) => false,
            Err(e) => {
                failed.get_or_insert_with(|| io::Error::other(format!("terminal {id}: {e}")));
                true
            }
        }
    });
    host.pending_terminal_exits = pending;
    failed.map_or(Ok(()), Err)
}

fn persist_exit(host: &mut Host, terminal: &LiveTerminal, id: &str) -> io::Result<()> {
    // Always acquire global state before terminal state; PTY output never takes global state.
    let mut live = lock(terminal)?;
    if !live.exited {
        return Ok(());
    }
    let state = if live.drained {
        ProcessState::Exited
    } else {
        ProcessState::Draining
    };
    let Some(position) = host.workspace.terminals.iter().position(|s| s.id == id) else {
        return Ok(());
    };
    let current = &host.workspace.terminals[position];
    if current.state == state && current.exit_code == live.exit_code {
        return Ok(());
    }
    let mut next = host.workspace.clone();
    let session = &mut next.terminals[position];
    session.state = state;
    session.exit_code = live.exit_code;
    let status = serde_json::to_vec(session).map_err(io::Error::other)?;
    let mut released = vec![];
    for agent in &mut next.agent_sessions {
        if agent.terminal.as_deref() == Some(id) {
            if agent.current {
                released.push(agent.transcript.clone());
            }
            agent.current = false;
        }
    }
    host.commit(next)?;
    host.released_logs.extend(released);
    if host.recognition.terminal_reports.remove(id).is_some() {
        if let Err(e) = host.publish_status() {
            eprintln!("publish terminal {id} recognition: {e}");
        }
    }
    if let Some(events) = &host.log_events {
        for agent in host
            .workspace
            .agent_sessions
            .iter()
            .filter(|a| a.terminal.as_deref() == Some(id))
        {
            events.file(std::path::PathBuf::from(&agent.transcript));
        }
    }
    live.broadcast(STATUS, status);
    drop(live);
    if state == ProcessState::Exited {
        release_ended(host);
    }
    Ok(())
}

/// Lets go of closed terminals once they have ended: their pty and scrollback are no
/// use to anyone, and macOS shares a few hundred ptys among all programs. Only one whose
/// tab or pane was closed goes; one launched and not yet placed may still be shown.
pub(super) fn release_ended(host: &mut Host) {
    let Host {
        closed,
        terminals,
        workspace,
        ..
    } = host;
    closed.retain(|id| {
        // A physically ended PTY may still be needed to retry its exit write.
        let ended = !terminals.contains_key(id)
            || workspace
                .terminals
                .iter()
                .any(|t| &t.id == id && t.state == ProcessState::Exited);
        if ended {
            terminals.remove(id);
        }
        !ended
    });
}

/// How a terminal's process end is seen: a child this host spawned, or, after a handoff,
/// a process the previous host started, watched by pid (its exit code is then unknown).
pub(super) enum Reaper {
    Child(term::Child),
    Pid(u32),
}
/// Registers a running terminal and starts reading its output and waiting for its end.
pub(super) fn run_live(
    host: &mut Host,
    shared: &Shared,
    id: String,
    live: Live,
    reader: term::Reader,
    replies: Arc<Mutex<Vec<u8>>>,
    reaper: Reaper,
) {
    let terminal = Arc::new(Mutex::new(live));
    host.terminals.insert(id.clone(), Arc::clone(&terminal));
    let shared_read = Arc::clone(shared);
    let terminal_read = Arc::clone(&terminal);
    let id_read = id.clone();
    thread::spawn(move || {
        if let Err(e) = pump(reader, &terminal_read, replies, &shared_read, &id_read) {
            eprintln!("terminal {id_read}: {e}");
        }
        if let Ok(mut live) = lock(&terminal_read) {
            live.drained = true;
        }
        if let Err(e) = record_exit(&shared_read, &terminal_read, &id_read) {
            eprintln!("persist terminal {id_read}: {e}");
        }
    });
    let shared_wait = Arc::clone(shared);
    let ended = move |code: Option<i32>| {
        if let Ok(mut live) = lock(&terminal) {
            live.exited = true;
            live.exit_code = code;
        }
        if let Err(e) = record_exit(&shared_wait, &terminal, &id) {
            eprintln!("persist exit {id}: {e}");
        }
    };
    match reaper {
        Reaper::Child(mut child) => {
            thread::spawn(move || match child.wait() {
                Ok(code) => ended(code),
                Err(error) => eprintln!("wait terminal: {error}"),
            });
        }
        Reaper::Pid(pid) => {
            let ended = Arc::new(Mutex::new(Some(ended)));
            let fire = Arc::clone(&ended);
            let watch = fibo_platform::exit_watch::ExitWatch::new(move |_| {
                if let Some(ended) = fire.lock().ok().and_then(|mut e| e.take()) {
                    ended(None);
                }
            });
            match watch.and_then(|w| w.watch(pid)) {
                Ok(true) => (),
                // Gone before the watch began, or no watch at all. Registration holds
                // the host lock, so settle it after returning instead of locking it twice.
                _ => {
                    if let Some(ended) = ended.lock().ok().and_then(|mut e| e.take()) {
                        thread::spawn(move || ended(None));
                    }
                }
            }
        }
    }
}

pub(super) fn pump(
    mut reader: term::Reader,
    terminal: &LiveTerminal,
    replies: Arc<Mutex<Vec<u8>>>,
    shared: &Shared,
    id: &str,
) -> io::Result<()> {
    let mut bytes = vec![0; 64 * 1024];
    // One screen check per output burst once the screen has been still; no timer otherwise.
    let mut quiet_at: Option<Instant> = None;
    // A running turn ticks its working line every second, so its screen is never quiet:
    // while output flows, the screen is also read for that line, at most this often.
    let mut busy_read: Option<Instant> = None;
    loop {
        let wait = quiet_at.map(|at| at.saturating_duration_since(Instant::now()));
        // Only reading the PTY ends this loop. Screen checks, query replies and titles are
        // side work: if they fail, the terminal must keep streaming instead of freezing.
        // Waiting may block. On Unix, take bytes only under the same lock used to
        // snapshot for handoff, so nothing can be stuck in the retired pump's buffer.
        #[cfg(unix)]
        let (read, live) = if reader.wait_ready(wait)? {
            let live = lock(terminal)?;
            (reader.read_ready(&mut bytes)?, Some(live))
        } else {
            (term::Read::Quiet, None)
        };
        #[cfg(not(unix))]
        let (read, live) = (reader.next(&mut bytes, wait)?, None);
        let n = match read {
            term::Read::Data(n) => n,
            term::Read::Closed => return Ok(()),
            term::Read::Quiet => {
                drop(live);
                quiet_at = check_screen_wait(terminal, shared, id).unwrap_or_else(|e| {
                    eprintln!("terminal {id}: screen check: {e}");
                    None
                });
                continue;
            }
        };
        quiet_at = Some(Instant::now() + SCREEN_QUIET);
        let mut live = match live {
            Some(live) => live,
            None => lock(terminal)?,
        };
        let Live {
            marks, master, pid, ..
        } = &mut *live;
        let finished = marks.scan(&bytes[..n], Instant::now());
        let handoff_end =
            marks.take_handoff_prompt(|| master.foreground_group() == Some(*pid as i32));
        // Back at the prompt: nothing a program that died mid-run left on stays on.
        let ends: Vec<usize> = handoff_end
            .into_iter()
            .chain(finished.iter().map(|f| f.end))
            .collect();
        let out = crate::prompt_modes::feed(&mut live.vt, &bytes[..n], &ends).into_owned();
        let response = std::mem::take(&mut *lock(&replies)?);
        if !response.is_empty() {
            live.input.reply(response);
        }
        live.broadcast(OUTPUT, out);
        let scan = live.reports.scan(&bytes[..n]);
        // A program asking whether we speak the status protocol gets its answer.
        if !scan.reply.is_empty() {
            live.input.reply(scan.reply);
        }
        if let Some(said) = scan.change {
            // Host before Live is the lock order; release this terminal first.
            drop(live);
            if let Err(e) = lock(shared).and_then(|mut host| host.program_said(id, said)) {
                eprintln!("terminal {id}: program status: {e}");
            }
            live = lock(terminal)?;
        }
        if !finished.is_empty() {
            let pwd = live.vt.pwd(&super::hostname());
            // Host before Live is the lock order; release this terminal first.
            drop(live);
            match lock(shared) {
                Ok(mut host) => host.commands_finished(id, pwd, finished),
                Err(e) => eprintln!("terminal {id}: command hooks: {e}"),
            }
            live = lock(terminal)?;
        }
        // Compare in place: output chunks are hot, title changes are rare.
        let changed = live
            .vt
            .terminal()
            .title()
            .ok()
            .filter(|t| *t != live.title)
            .map(str::to_owned);
        if let Some(title) = &changed {
            live.title = title.clone();
        }
        // The same for OSC 7, sent with every prompt but new only after a `cd`.
        let moved = (live.vt.terminal().pwd().ok())
            .filter(|p| *p != live.pwd)
            .map(str::to_owned);
        let moved = moved.and_then(|url| {
            live.pwd = url;
            live.vt.pwd(&super::hostname())
        });
        let tail = if busy_read.is_none_or(|at| at.elapsed() >= SCREEN_BUSY_EVERY) {
            busy_read = Some(Instant::now());
            Some(live.vt.tail_text(usize::from(live.rows))?)
        } else {
            None
        };
        // Host before Live is the lock order; release this terminal first.
        drop(live);
        if let Some(title) = changed {
            if let Err(e) = lock(shared).and_then(|mut host| host.title_changed(id, &title)) {
                eprintln!("terminal {id}: title: {e}");
            }
        }
        if let Some(dir) = moved {
            if let Err(e) = lock(shared).and_then(|mut host| host.shell_moved(id, dir)) {
                eprintln!("terminal {id}: folder: {e}");
            }
        }
        if let Some(tail) = tail {
            if let Err(e) = lock(shared).and_then(|mut host| host.screen_busy(id, &tail)) {
                eprintln!("terminal {id}: working line: {e}");
            }
        }
    }
}

pub(super) struct Attachment {
    pub(super) terminal: LiveTerminal,
    pub(super) connection: u64,
    pub(super) socket: local::Stream,
}
impl Drop for Attachment {
    fn drop(&mut self) {
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
        if let Ok(mut live) = self.terminal.lock() {
            live.subscribers.remove(&self.connection);
            live.reconcile_owner();
        }
    }
}
pub(super) fn attach(
    mut stream: local::Stream,
    terminal: LiveTerminal,
    connection: u64,
    takeover: bool,
    watch: bool,
    host: Shared,
    terminal_id: String,
) -> io::Result<()> {
    let guard = Attachment {
        terminal: Arc::clone(&terminal),
        connection,
        socket: stream.try_clone()?,
    };
    let (tx, rx) = sync_channel::<Frame>(128);
    let lagged = Arc::new(AtomicBool::new(false));
    let (snapshot, writable, cols, rows) = {
        let mut live = lock(&terminal)?;
        let snapshot = live.vt.snapshot()?;
        live.reconcile_owner();
        if watch {
            live.watchers.insert(connection);
        } else if takeover || live.owner.is_none() {
            live.owner = Some(connection);
        }
        let writable = live.owner == Some(connection) && !live.exited;
        live.subscribers.insert(
            connection,
            Subscriber {
                tx: tx.clone(),
                socket: stream.try_clone()?,
                lagged: Arc::clone(&lagged),
            },
        );
        live.reconcile_owner();
        (snapshot, writable, live.cols, live.rows)
    };
    send(
        &mut stream,
        CONTROL,
        &Reply::Attached {
            writable,
            cols,
            rows,
        },
    )?;
    // From here only the writer thread below writes to this socket, holding no lock. The
    // connection's 5-second write timeout would cut a viewer that stops reading for longer
    // (a stalled window) in the middle of a frame; a full queue marks it lagged and resyncs
    // it instead, and a viewer that goes away fails the write at once.
    stream.set_write_timeout(None)?;
    let mut writer = stream.try_clone()?;
    let writer_guard = stream.try_clone()?;
    let writer_terminal = Arc::clone(&terminal);
    let writer_lagged = Arc::clone(&lagged);
    thread::spawn(move || {
        let result = (|| -> io::Result<()> {
            let usual = widen_for(&writer, snapshot.len());
            for chunk in snapshot.chunks(MAX_FRAME - 1) {
                write_frame(&mut writer, SNAPSHOT, chunk)?;
            }
            write_frame(&mut writer, READY, &[])?;
            if let Some(usual) = usual {
                let _ = writer.set_send_buffer(usual);
            }
            for (kind, data) in rx.iter() {
                if writer_lagged.load(Ordering::Acquire) {
                    // A burst outran this viewer: skip the stale backlog and send the
                    // current screen instead of cutting the connection.
                    for (kind, data) in resync(&writer_terminal, connection, &rx)? {
                        write_frame(&mut writer, kind, &data)?;
                    }
                    continue;
                }
                write_frame(&mut writer, kind, &data)?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            eprintln!("terminal stream ended: {e}");
        }
        let _ = writer_guard.shutdown(std::net::Shutdown::Both);
    });
    // The socket is read on its own thread into a queue counted in bytes, so input never
    // waits behind this terminal's or the host's lock: a stall here only grows the queue,
    // it no longer backs the window up until it drops keys (`fibo_core::outbox`).
    let inbox = Arc::new(fibo_core::outbox::Outbox::new(INBOX_LIMIT));
    let ended = Arc::new(Mutex::new(None::<io::Error>));
    {
        let (inbox, ended, tx) = (Arc::clone(&inbox), Arc::clone(&ended), tx.clone());
        let mut reader = stream.try_clone()?;
        thread::spawn(move || {
            loop {
                match super::client::request_frame(&mut reader) {
                    // A complete frame this host cannot read gets an error and the rest still
                    // go through; only a broken stream ends the connection.
                    Ok(Err(unsupported)) => {
                        if let Ok(bytes) = serde_json::to_vec(&Reply::Error(unsupported)) {
                            let _ = tx.try_send((ACK, Arc::new(bytes)));
                        }
                    }
                    Ok(Ok(request)) => {
                        if inbox.push(request) == Err(fibo_core::outbox::Refused::Full) {
                            let refused = Reply::Error("输入积压超过 4 MiB，这段没写进终端".into());
                            if let Ok(bytes) = serde_json::to_vec(&refused) {
                                let _ = tx.try_send((ACK, Arc::new(bytes)));
                            }
                        }
                    }
                    Err(e) => {
                        *ended.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                        inbox.close();
                        return;
                    }
                }
            }
        });
    }
    while let Some(batch) = inbox.take() {
        let (mut typed_ok, mut submitted_ok) = (false, false);
        let mut replies = Vec::with_capacity(batch.len());
        for request in batch {
            let submitted = matches!(&request, Request::Input {bytes, ..} if bytes.contains(&b'\r') || bytes.contains(&b'\n'));
            let typed = matches!(&request, Request::Input { .. });
            let result = (|| -> io::Result<()> {
                let mut live = lock(&terminal)?;
                if live.owner != Some(connection) || live.exited {
                    return Err(io::Error::other("只读或进程已退出；需明确接管"));
                }
                match request {
                    Request::Input { bytes, lossy } => {
                        if bytes.len() > 64 * 1024 {
                            return Err(io::Error::other("单次输入超过 64 KiB"));
                        }
                        if !lossy {
                            live.input_at = Some(Instant::now());
                        }
                        // The program may wait for us to read its output before reading this.
                        let input = live.input.clone();
                        drop(live);
                        if lossy {
                            input.write_pointer(bytes)?;
                        } else {
                            input.write(bytes)?;
                        }
                    }
                    Request::Scheme(scheme) => live.vt.set_scheme(scheme)?,
                    Request::Colors(colors) => live.vt.set_colors(colors)?,
                    Request::ClearHistory => {
                        let clear = fibo_core::terminal::clear_history(live.vt.terminal())?;
                        if !clear.is_empty() {
                            // Same bytes into the daemon's terminal and every display, in output order.
                            live.vt.feed(&clear);
                            live.broadcast(OUTPUT, clear);
                        }
                    }
                    Request::Resize {
                        cols,
                        rows,
                        cell_width,
                        cell_height,
                    } => {
                        geometry(cols, rows)?;
                        live.cell.set(cell_width, cell_height);
                        live.master.resize(cols, rows, (cell_width, cell_height))?;
                        live.vt.resize(cols, rows)?;
                        live.cols = cols;
                        live.rows = rows;
                        live.broadcast(
                            RESIZED,
                            serde_json::to_vec(&(cols, rows)).map_err(io::Error::other)?,
                        );
                    }
                    _ => {
                        return Err(io::Error::other(
                            "attached connection accepts input, resize and scheme only",
                        ));
                    }
                }
                Ok(())
            })();
            typed_ok |= typed && result.is_ok();
            submitted_ok |= submitted && result.is_ok();
            replies.push(
                result
                    .map(|_| Reply::Ok)
                    .unwrap_or_else(|e| Reply::Error(e.to_string())),
            );
        }
        // Once per batch, not per key: these take the host's lock. Before the acknowledgements:
        // whoever answered a prompt reads the workspace on the ack and must find it answered.
        let settled = (|| -> io::Result<()> {
            if typed_ok {
                // The user is answering here; the prompt is no longer waiting on them.
                lock(&host)?.answer_screen_wait(&terminal_id)?;
            }
            if submitted_ok {
                record_submission(&host, &terminal_id)?;
            }
            Ok(())
        })();
        for reply in replies {
            // A lagging viewer misses this acknowledgement; its resync says where it stands.
            if let Err(std::sync::mpsc::TrySendError::Full(_)) = tx.try_send((
                ACK,
                Arc::new(serde_json::to_vec(&reply).map_err(io::Error::other)?),
            )) {
                lagged.store(true, Ordering::Release);
            }
        }
        settled?;
    }
    let _ = &guard;
    let reason = ended.lock().unwrap_or_else(|p| p.into_inner()).take();
    Err(reason.unwrap_or_else(|| io::ErrorKind::UnexpectedEof.into()))
}

#[cfg(test)]
mod shutdown_tests;
