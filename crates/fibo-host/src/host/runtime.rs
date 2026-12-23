use super::*;
use fibo_platform::local;

// Running and stale deadlines change projected status even when no deferred
// decision needs to be reopened.
fn publish_deadline(host: &mut Host, now: u64) -> io::Result<()> {
    if !host.workspace.outcomes_due(now) {
        return host.bump_overlay_revision();
    }
    let mut next = host.workspace.clone();
    next.expire_outcomes(now);
    host.commit(next)
}

// Wait for a deadline or a terminal exit that needs another write. No periodic polling.
pub(super) fn start_deadlines(shared: &Shared) -> io::Result<()> {
    let (tx, rx) = sync_channel(1);
    lock(shared)?.deadlines = Some(tx);
    let weak = Arc::downgrade(shared);
    let mut writes = WorkerHealth::new(shared, HostWorker::ExitWrites);
    thread::spawn(move || {
        let mut child_dialogs_at = 0;
        let mut run = |writes: &mut WorkerHealth| -> io::Result<()> {
            loop {
                let Some(shared) = weak.upgrade() else {
                    return Ok(());
                };
                let deadline = {
                    let mut host = lock(&shared)?;
                    let exit_writes = retry_terminal_exits(&mut host);
                    let agent_exits = host.retry_agent_exits();
                    let now = fibo_core::content::now();
                    if host.workspace.outcomes_due(now) {
                        let mut next = host.workspace.clone();
                        next.expire_outcomes(now);
                        host.commit(next)?;
                    }
                    let outcome = host.workspace.next_deadline(now);
                    let dialogs = host.child_dialogs();
                    let check = if dialogs.is_empty() {
                        None
                    } else {
                        if child_dialogs_at <= now {
                            host.reconcile(&shared, dialogs);
                            child_dialogs_at = now + CHILD_DIALOG_EVERY;
                        }
                        Some(child_dialogs_at)
                    };
                    exit_writes.and(agent_exits)?;
                    (outcome, check.into_iter().chain(outcome).min())
                };
                // A successful pass has drained both retry queues. Don't wait
                // for another event (there might never be one) to tell windows.
                writes.recovered();
                drop(shared);
                let (outcome, deadline) = deadline;
                let result = match deadline {
                    Some(at) => rx.recv_timeout(std::time::Duration::from_secs(
                        at.saturating_sub(fibo_core::content::now()),
                    )),
                    None => rx
                        .recv()
                        .map_err(|_| std::sync::mpsc::RecvTimeoutError::Disconnected),
                };
                match result {
                    Ok(()) => (),
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                    // Woken only to look at subagents' dialogs again: the loop does that.
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                        if outcome.is_none_or(|at| at > fibo_core::content::now()) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        let Some(shared) = weak.upgrade() else {
                            return Ok(());
                        };
                        let mut host = lock(&shared)?;
                        publish_deadline(&mut host, fibo_core::content::now())?;
                    }
                }
            }
        };
        // A busy or full disk can stop both kinds of write. Resume with the same
        // backoff as the log subscription, with no host lock held during the wait.
        let mut retry = SUBSCRIPTION_RETRY_MIN;
        loop {
            let started = Instant::now();
            let Err(e) = run(&mut writes) else { return };
            writes.failed();
            if started.elapsed() > SUBSCRIPTION_RETRY_MAX {
                retry = SUBSCRIPTION_RETRY_MIN;
            }
            log::warn!("outcome or process exit write failed, retrying in {retry:?}: {e}");
            thread::sleep(retry);
            retry = (retry * 2).min(SUBSCRIPTION_RETRY_MAX);
        }
    });
    Ok(())
}
/// A terminal fully prepared while the previous host still owns its process.
struct Taken {
    id: String,
    live: Live,
    reader: term::Reader,
    replies: Arc<Mutex<Vec<u8>>>,
    report: Option<ProgramReport>,
    hook_token: Option<String>,
    wait: Option<HandedWait>,
}
struct Takeover {
    stream: local::Stream,
    terminals: Vec<Taken>,
    closing: Vec<HandedClose>,
    reports: Option<HandedReports>,
}
fn take_over(root: &Path, expected: Option<&str>) -> io::Result<Takeover> {
    let mut stream = local::Stream::connect(root.join("workbench.sock"))?;
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    send(&mut stream, CONTROL, &Request::Hello { major: MAJOR })?;
    match receive::<Reply>(&mut stream)? {
        Reply::Hello {
            major: MAJOR,
            instance,
            ..
        } => {
            // A new owner can appear while this process starts or prepares its store.
            // Check on the very connection about to freeze the old host.
            if expected.is_some_and(|selected| instance.is_empty() || selected != instance) {
                return Err(io::Error::other("the selected host changed before handoff"));
            }
        }
        other => return Err(io::Error::other(format!("old host refused: {other:?}"))),
    }
    send(&mut stream, CONTROL, &Request::Handoff)?;
    // A host from before handoffs drops the connection at the unknown request.
    let (terminals, closing, reports) = match receive::<Reply>(&mut stream) {
        Ok(Reply::Handoff {
            terminals,
            closing,
            reports,
        }) => (terminals, closing, reports),
        other => {
            return Err(io::Error::other(format!(
                "the running host cannot hand its terminals over: {other:?}"
            )));
        }
    };
    let mut snapshots = vec![];
    for _ in &terminals {
        let mut snapshot = vec![];
        let (scanner, report) = loop {
            match read_frame(&mut stream)? {
                (SNAPSHOT, bytes) => snapshot.extend(bytes),
                (READY, bytes) => break crate::program_status::Scanner::from_handoff(&bytes)?,
                (kind, _) => return Err(io::Error::other(format!("unexpected frame {kind}"))),
            }
        };
        snapshots.push((snapshot, scanner, report));
    }
    let masters = term::receive_masters(&stream, terminals.len())?;
    let taken = terminals
        .into_iter()
        .zip(snapshots)
        .zip(masters)
        .map(|((handed, (snapshot, scanner, report)), master)| {
            let mut vt = Vt::restore(&snapshot)?;
            let replies = Arc::new(Mutex::new(Vec::new()));
            let out = Arc::clone(&replies);
            vt.on_reply(move |bytes| {
                if let Ok(mut out) = out.lock() {
                    out.extend_from_slice(bytes);
                }
            })?;
            let cell = CellPixels::default();
            cell.set(handed.cell.0, handed.cell.1);
            vt.set_cell_pixels(handed.cell)?;
            vt.answer_queries(cell.clone())?;
            let reader = master.reader()?;
            let input = Input::start(&master, &handed.id)?;
            Ok(Taken {
                id: handed.id,
                live: Live {
                    vt,
                    master,
                    input,
                    cols: handed.cols,
                    rows: handed.rows,
                    pid: handed.pid,
                    owner: None,
                    subscribers: HashMap::new(),
                    watchers: Default::default(),
                    exited: false,
                    drained: false,
                    status: None,
                    exit_code: None,
                    hung_up: false,
                    title: handed.title,
                    cell,
                    input_at: None,
                    marks: crate::command_marks::Marks::after_handoff(),
                    reports: scanner,
                    pwd: String::new(),
                },
                reader,
                replies,
                report,
                hook_token: handed.hook_token,
                wait: handed.wait,
            })
        })
        .collect::<io::Result<Vec<_>>>()?;
    // No ACK yet: failure while preparing the store, watcher or listening socket must
    // leave the old host alive. Dropping this connection makes it resume serving.
    Ok(Takeover {
        stream,
        terminals: taken,
        closing,
        reports,
    })
}
/// What starting would trip over that does not wait on the old host leaving: an entry
/// where either listening socket goes that is not one.
fn ready_to_take_over(root: &Path) -> io::Result<()> {
    for name in ["workbench.sock", ".sock-start", "hook.sock", ".hook-start"] {
        if local::at_path(&root.join(name))? == local::AtPath::Other {
            return Err(io::Error::other(format!(
                "not taking over: {name} in the runtime is not this user's socket"
            )));
        }
    }
    Ok(())
}

fn prepare_startup(
    store: &Store,
    kept: &std::collections::HashSet<String>,
    index: &crate::log_index::Index,
    instance: &str,
) -> io::Result<Workspace> {
    crate::log_index::Index::create_schema(store.startup_connection())?;
    let mut workspace = store.prepare_keeping(kept)?;
    workspace.outcome_versions = fibo_core::model::OutcomeVersions::begin(instance.into());
    load_startup_cards(store, index, &mut workspace)?;
    Ok(workspace)
}

fn load_startup_cards(
    store: &Store,
    index: &crate::log_index::Index,
    workspace: &mut Workspace,
) -> io::Result<()> {
    let db = store.startup_connection();
    for s in &workspace.agent_sessions {
        if let Some(card) = index.startup_card(db, s.runtime, &s.cli_session_id, &s.transcript)? {
            workspace
                .content
                .insert(s.id.clone(), std::sync::Arc::new(card));
        }
    }
    Ok(())
}

fn finish_inherited_startup(
    host: &mut Host,
    root: &Path,
    kept: &std::collections::HashSet<String>,
    index: &crate::log_index::Index,
) -> io::Result<()> {
    // Prepare on each attempt. Dropping a failed transaction leaves the
    // previous workspace intact and lets a later attempt read it from disk.
    let store = Store::begin_startup(root)?;
    let workspace = prepare_startup(&store, kept, index, &host.instance)?;
    store.finish_startup()?;
    host.store = store;
    host.workspace = workspace;
    Ok(())
}

pub(super) fn serve_runtime(
    root: &Path,
    roots: Vec<(Agent, std::path::PathBuf)>,
    recent_days: u64,
    takeover: bool,
    expected: Option<&str>,
) -> io::Result<()> {
    fibo_platform::fs::secure_dir(root)?;
    // `fibo serve` set this up already; a host started in-process (a test's fixture) gets
    // the same file here.
    if let Err(e) = fibo_platform::log_file::init(fibo_platform::log_file::Sink::File {
        path: &root.join("host.log"),
        stderr: fibo_platform::log_file::Stderr::Join,
    }) {
        eprintln!("fibo: host.log: {e}");
    }
    fibo_core::verbose_log::apply(fibo_core::verbose_log::saved());
    if !std::sync::LazyLock::force(&BUILD).launch.is_empty() {
        // Every terminal inherits it: say so where whoever started it will look.
        log::warn!(
            "not started by the window ({:?}); its terminals inherit this. Open the app to start the host itself",
            BUILD.launch
        );
    }
    // Only one contender may prepare a listener, or enter the gap between generations.
    let startup_lock = fibo_platform::fs::lock_file(&root.join(".host-start.lock"))?;
    startup_lock
        .try_lock()
        .map_err(|_| io::Error::other("a daemon is already starting on this runtime"))?;
    let instance_lock = fibo_platform::fs::lock_file(&root.join("host.lock"))?;
    if !takeover {
        instance_lock
            .try_lock()
            .map_err(|_| io::Error::other("a daemon already owns this runtime"))?;
    }
    ready_to_take_over(root)?;
    let socket = root.join("workbench.sock");
    let hook_socket = root.join("hook.sock");
    // The public sockets must still reach the old host throughout preparation.
    let pending_socket = root.join(".sock-start");
    let pending_hook = root.join(".hook-start");
    for pending in [&pending_socket, &pending_hook] {
        if local::at_path(pending)? == local::AtPath::MySocket {
            fs::remove_file(pending)?;
        }
    }
    let listener = local::Listener::bind(&pending_socket)?;
    local::restrict(&pending_socket)?;
    let hook_listener = local::Listener::bind(&pending_hook)?;
    local::restrict(&pending_hook)?;
    let handoff_started = Instant::now();
    let instance = uuid::Uuid::new_v4().to_string();
    // Phase 1 (unfrozen): when taking over, validate persisted workspace, cards, index forks
    // and exit watcher BEFORE freezing the old host with `Request::Handoff`. That keeps the
    // old host's frozen window bounded to snapshot + FD transfer alone, and rejects a damaged
    // database without ever pausing live terminals.
    let (store, mut index, workspace, workspace_loaded) = if takeover {
        let empty = std::collections::HashSet::new();
        let (store, mut workspace) = Store::open_existing_for_handoff(root, &empty)?;
        let workspace_loaded = Instant::now();
        let index = crate::log_index::Index::connect_existing(root, roots)?;
        load_startup_cards(&store, &index, &mut workspace)?;
        (store, index, workspace, workspace_loaded)
    } else {
        let store = Store::begin_startup(root)?;
        let index = crate::log_index::Index::connect(root, roots)?;
        let workspace = prepare_startup(&store, &Default::default(), &index, &instance)?;
        (store, index, workspace, Instant::now())
    };
    index.recent_days = recent_days;
    let host = Arc::new(Mutex::new(Host {
        remote: None,
        store,
        index: index.fork_current()?,
        transcripts: Arc::new(Mutex::new(index.fork_current()?)),
        recognition: RecognitionStatus::default(),
        log_events: None,
        new_roots: None,
        recognition_subscribers: HashMap::new(),
        event_subscribers: HashMap::new(),
        events: Default::default(),
        status_log: Default::default(),
        exits: None,
        terminal_pids: HashMap::new(),
        agent_pids: HashMap::new(),
        unbound_pids: HashMap::new(),
        released_logs: Default::default(),
        unrecorded_pids: HashMap::new(),
        submits: HashMap::new(),
        input_probes: Default::default(),
        started_clis: HashMap::new(),
        deadlines: None,
        pending_terminal_exits: Default::default(),
        pending_agent_exits: Default::default(),
        myself: std::sync::Weak::new(),
        http_asks: HashMap::new(),
        screen_waits: HashMap::new(),
        screen_answered: HashMap::new(),
        waits: HashMap::new(),
        title_busy: HashMap::new(),
        screen_busy: HashMap::new(),
        hooks: Default::default(),
        report_back: report_back::ReportBack::default(),
        shell_watch: Default::default(),
        scheduler: Default::default(),
        keeper: Default::default(),
        reconciled: HashMap::new(),
        workspace,
        terminals: HashMap::new(),
        terminal_tokens: HashMap::new(),
        closed: Default::default(),
        launch: None,
        instance,
    }));
    lock(&host)?.myself = Arc::downgrade(&host);
    let weak = Arc::downgrade(&host);
    lock(&host)?.exits = Some(fibo_platform::exit_watch::ExitWatch::new(move |pid| {
        if let Some(host) = weak.upgrade() {
            let handed = lock(&host)
                .ok()
                .and_then(|mut h| h.terminal_pids.remove(&pid));
            if let Some((id, terminal)) = handed {
                if let Ok(mut live) = lock(&terminal) {
                    live.exited = true;
                    live.exit_code = None;
                }
                if let Err(e) = record_exit(&host, &terminal, &id) {
                    log::error!("persist exit {id}: {e}");
                }
            }
            if let Err(e) = lock(&host).and_then(|mut h| h.observed_exit(pid)) {
                log::error!("persist Agent exit: {e}");
            }
        }
    })?);
    let prepared_at = Instant::now();
    // Phase 2 (frozen transfer): freeze the old host only after preparation succeeded.
    let (handoff, taken, closing) = if takeover {
        ready_to_take_over(root)?;
        if local::at_path(&pending_socket)? != local::AtPath::MySocket {
            return Err(io::Error::other("the prepared socket is missing"));
        }
        let Takeover {
            stream,
            terminals,
            closing,
            reports,
        } = take_over(root, expected)?;
        lock(&host)?.report_back = report_back::ReportBack::from_handoff(reports);
        (Some(stream), terminals, closing)
    } else {
        (None, vec![], vec![])
    };
    let descriptors_received = Instant::now();
    let kept: std::collections::HashSet<String> = taken.iter().map(|t| t.id.clone()).collect();
    if let Some(mut stream) = handoff {
        // Recheck after transfer, before the old host can let the PTYs go.
        ready_to_take_over(root)?;
        if local::at_path(&pending_socket)? != local::AtPath::MySocket
            || local::at_path(&pending_hook)? != local::AtPath::MySocket
        {
            return Err(io::Error::other("the prepared socket is missing"));
        }
        log::info!(
            "handoff prepare: descriptors_ms={} workspace_ms={} index_and_watcher_ms={}",
            (descriptors_received - prepared_at).as_millis(),
            (workspace_loaded - handoff_started).as_millis(),
            (prepared_at - workspace_loaded).as_millis(),
        );
        write_frame(&mut stream, ACK, HANDOFF_TAKEN)?;
        // The old owner can now exit. Keep its PTYs open while the runtime
        // becomes writable, including when that takes longer than one attempt.
        retry_runtime(
            "acquire inherited runtime lock",
            || instance_lock.lock(),
            Duration::from_millis(100),
        );
        retry_runtime(
            "persist handoff recovery",
            || finish_inherited_startup(&mut *lock(&host)?, root, &kept, &index),
            Duration::from_millis(250),
        );
    } else {
        lock(&host)?.store.finish_startup()?;
    }
    // Only the new owner publishes hints other processes use to find it.
    if let Err(e) = pty::announce_host(root) {
        log::warn!("announce host to terminals: {e}");
    }
    if let Err(e) = pty::install_shell_integration(root) {
        log::warn!("install shell integration: {e}");
    }
    wait_log::start(root);
    super::exit_log::start(root);
    for t in taken {
        let pid = t.live.pid;
        let mut guard = lock(&host)?;
        if let Some(report) = t.report {
            guard
                .recognition
                .terminal_reports
                .insert(t.id.clone(), report);
        }
        if let Some(wait) = t.wait {
            guard.restore_wait(&t.id, wait);
        }
        if let Some(token) = t.hook_token {
            guard.terminal_tokens.insert(t.id.clone(), token);
        }
        run_live(
            &mut guard,
            &host,
            t.id,
            t.live,
            t.reader,
            t.replies,
            Reaper::Pid(pid),
        );
    }
    {
        let mut guard = lock(&host)?;
        match guard.store.close_plans() {
            Ok(plans) => {
                for (request, plan) in plans {
                    resume_closed_terminal(&mut guard, plan, Some(&request));
                }
            }
            Err(error) => log::warn!("recover close timers: {error}"),
        }
        for plan in closing {
            if !guard.closed.contains_key(&plan.terminal) {
                resume_closed_terminal(&mut guard, plan, None);
            }
        }
        if let Err(e) = guard.archive_idle() {
            log::warn!("archiving idle conversations at start: {e}");
        }
    }
    // A terminal the older host started with an Agent may still wait on it, and nothing here
    // announces that Agent either: no Enter, and a CLI resuming a conversation writes nothing
    // to its log until it is spoken to. One still loading when the terminals were handed over
    // is looked for as at its launch, or it ties nothing until something else changes.
    let waiting: Vec<String> = (lock(&host)?.workspace.agent_starts.keys())
        .filter(|terminal| kept.contains(*terminal))
        .cloned()
        .collect();
    for terminal in waiting {
        super::launch_probe::look_for_started(&host, &terminal);
    }
    start_deadlines(&host)?;
    archive::start_archiving(&host);
    crate::store::reclaim::start(root);
    shell_watch::start(&host)?;
    super::scheduled::start(&host)?;
    super::awake::start(&host)?;
    super::background_jobs::start(&host, &index.roots);
    super::history_reader::start(&host);
    start_subscription(Arc::clone(&host), index);
    {
        let weak = Arc::downgrade(&host);
        let supervisor = remote::Supervisor::start(root, move || {
            let Some(host) = weak.upgrade() else {
                return;
            };
            let Some(remote) = lock(&host).ok().and_then(|h| h.remote.clone()) else {
                return;
            };
            let status = remote.status();
            if let Err(e) = lock(&host).and_then(|mut h| h.apply_remote(status)) {
                log::warn!("publish remote status: {e}");
            }
        });
        {
            let mut h = lock(&host)?;
            if !h.report_back.is_empty() {
                let workspace = h.snapshot();
                h.deliver_reports(&workspace);
            }
            h.remote = Some(Arc::clone(&supervisor));
        }
        let status = supervisor.status();
        if let Err(e) = lock(&host)?.apply_remote(status) {
            log::warn!("publish remote status: {e}");
        }
    }
    // An inherited terminal has no other host by now. A temporarily obstructed
    // public name may delay reconnecting, but must not make this owner exit.
    if takeover {
        retry_runtime(
            "publish hook socket",
            || fs::rename(&pending_hook, &hook_socket),
            Duration::from_millis(250),
        );
        retry_runtime(
            "publish workbench socket",
            || fs::rename(&pending_socket, &socket),
            Duration::from_millis(250),
        );
    } else {
        fs::rename(&pending_hook, &hook_socket)?;
        fs::rename(&pending_socket, &socket)?;
    }
    drop(startup_lock);
    log::info!("fibo listening on {}", socket.display());
    let connections = Arc::new(std::sync::atomic::AtomicU64::new(0));
    spawn_accept_loop(
        hook_listener,
        Arc::clone(&host),
        Arc::clone(&connections),
        SocketRole::Hook,
    );
    // Serves until the process ends: nothing a client does stops the host.
    accept_loop(listener, host, connections, SocketRole::Admin)
}

fn spawn_accept_loop(
    listener: local::Listener,
    host: Shared,
    connections: Arc<std::sync::atomic::AtomicU64>,
    role: SocketRole,
) {
    let mut listener_health = WorkerHealth::new(&host, HostWorker::HookListener);
    if let Err(e) = thread::Builder::new()
        .name("fibo-hook-accept".into())
        .spawn(move || {
            let _ = accept_loop(listener, host, connections, role);
        })
    {
        listener_health.stopped();
        log::warn!("start hook socket listener: {e}");
    }
}

fn accept_loop(
    listener: local::Listener,
    host: Shared,
    connections: Arc<std::sync::atomic::AtomicU64>,
    role: SocketRole,
) -> io::Result<()> {
    let (listening, dispatch) = match role {
        SocketRole::Admin => (HostWorker::ClientListener, HostWorker::ClientDispatch),
        SocketRole::Hook => (HostWorker::HookListener, HostWorker::HookDispatch),
    };
    let mut listening = WorkerHealth::new(&host, listening);
    let mut dispatch = WorkerHealth::new(&host, dispatch);
    loop {
        let index = connections.fetch_add(1, Ordering::Relaxed) + 1;
        let stream = retry_runtime(
            "accept client",
            || listening.observe(listener.accept()),
            Duration::from_millis(100),
        );
        let host = Arc::clone(&host);
        let served = thread::Builder::new().spawn(move || {
            if let Err(e) = serve_client_with_role(stream, host, index, role) {
                if !matches!(
                    e.kind(),
                    io::ErrorKind::UnexpectedEof
                        | io::ErrorKind::BrokenPipe
                        | io::ErrorKind::ConnectionReset
                ) {
                    log::info!("client disconnected: {e}");
                }
            }
        });
        // No thread for this client drops only its connection, not the host.
        if let Err(e) = dispatch.observe(served) {
            log::warn!("serve client: {e}");
        }
    }
}

/// Keep the PTYs alive while an operation needed by their host is failing.
fn retry_runtime<S>(
    action: &str,
    mut attempt: impl FnMut() -> io::Result<S>,
    pause: Duration,
) -> S {
    let mut failed = 0u32;
    loop {
        match attempt() {
            Ok(stream) => {
                if failed > 0 {
                    log::info!("{action}: recovered after {failed} failures");
                }
                return stream;
            }
            Err(e) => {
                failed += 1;
                // Once per streak, and then rarely: a listener broken for good must not
                // fill the log ten lines a second.
                if failed == 1 || failed.is_multiple_of(600) {
                    log::warn!("{action} failed ({failed} in a row): {e}");
                }
                thread::sleep(pause);
            }
        }
    }
}

#[cfg(test)]
mod socket_tests {
    use super::*;

    #[test]
    fn an_external_running_deadline_publishes_without_opening_a_write_transaction() {
        use fibo_core::content::{Content, Turn};
        let (mut host, root) = super::super::tests::fixture();
        let session = super::super::tests::session("external", 100, None, false);
        host.workspace.agent_sessions.push(session.into());
        host.workspace.content.insert(
            "external".into(),
            Arc::new(Content {
                turn: Turn::Running,
                interactive: true,
                updated: 100,
                ..Default::default()
            }),
        );
        let deadline = host.workspace.next_deadline(100).unwrap();
        let before = host.workspace.revision;
        let writes = host.store.count_commits();
        publish_deadline(&mut host, deadline).unwrap();
        assert_eq!(host.workspace.revision, before + 1);
        assert_eq!(writes.load(Ordering::SeqCst), 0);
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_inherited_startup_is_prepared_again_after_sqlite_rolls_back_commit() {
        let (mut host, root) = super::super::tests::fixture();
        let reader = rusqlite::Connection::open(root.join("workbench.sqlite")).unwrap();
        let revision = || -> u64 {
            u64::try_from(
                reader
                    .query_row("SELECT revision FROM meta", [], |row| row.get::<_, i64>(0))
                    .unwrap(),
            )
            .unwrap()
        };
        let before = revision();
        let loaded_before = host.workspace.revision;
        let index = host.index.fork_current().unwrap();
        let kept = Default::default();
        reader
            .execute_batch(
                "CREATE TABLE expected_parent(id INTEGER PRIMARY KEY);
                 CREATE TABLE require_parent(parent INTEGER REFERENCES expected_parent(id)
                     DEFERRABLE INITIALLY DEFERRED);
                 CREATE TRIGGER refuse_startup_commit AFTER UPDATE ON meta
                 BEGIN INSERT INTO require_parent VALUES (1); END;",
            )
            .unwrap();

        let error = finish_inherited_startup(&mut host, &root, &kept, &index).unwrap_err();
        assert!(error.to_string().contains("FOREIGN KEY"), "{error}");
        assert_eq!(host.workspace.revision, loaded_before);
        assert_eq!(revision(), before);

        reader
            .execute_batch("DROP TRIGGER refuse_startup_commit")
            .unwrap();
        finish_inherited_startup(&mut host, &root, &kept, &index).unwrap();
        assert_eq!(host.workspace.revision, before + 1);
        assert_eq!(revision(), before + 1);
        log::info!(
            "inherited startup revision {before} was committed as {}",
            revision()
        );
        drop(reader);
        drop(index);
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_accepts_do_not_end_the_host() {
        let mut left = 3;
        let client = retry_runtime(
            "accept client",
            || {
                if left == 0 {
                    return Ok("client");
                }
                left -= 1;
                Err(io::Error::from_raw_os_error(24)) // EMFILE
            },
            Duration::ZERO,
        );
        assert_eq!((client, left), ("client", 0));
    }

    #[cfg(unix)]
    #[test]
    fn a_temporarily_blocked_public_name_can_be_published() {
        let root = std::env::temp_dir().join(format!("fb-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir(&root).unwrap();
        let pending = root.join(".sock-start");
        let public = root.join("workbench.sock");
        // Bind through the production listener, using the authenticated local protocol path.
        let listener = local::Listener::bind(&pending).unwrap();
        fs::create_dir(&public).unwrap();
        let mut attempts = 0;
        retry_runtime(
            "publish workbench socket",
            || {
                attempts += 1;
                let result = fs::rename(&pending, &public);
                if attempts == 1 {
                    assert!(result.is_err());
                    fs::remove_dir(&public).unwrap();
                }
                result
            },
            Duration::ZERO,
        );
        assert_eq!(attempts, 2);
        let _client = local::Stream::connect(&public).unwrap();
        let _peer = listener.accept().unwrap();
        fs::remove_dir_all(root).unwrap();
    }
}
