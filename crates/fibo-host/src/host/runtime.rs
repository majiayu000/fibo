use super::*;
use fibo_platform::local;

// Wait for a deadline or a terminal exit that needs another write. No periodic polling.
pub(super) fn start_deadlines(shared: &Shared) -> io::Result<()> {
    let (tx, rx) = sync_channel(1);
    lock(shared)?.deadlines = Some(tx);
    let weak = Arc::downgrade(shared);
    thread::spawn(move || {
        let mut child_dialogs_at = 0;
        let mut run = || -> io::Result<()> {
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
                        let mut next = host.workspace.clone();
                        next.expire_outcomes(fibo_core::content::now());
                        host.commit(next)?;
                    }
                }
            }
        };
        // A busy or full disk can stop both kinds of write. Resume with the same
        // backoff as the log subscription, with no host lock held during the wait.
        let mut retry = SUBSCRIPTION_RETRY_MIN;
        loop {
            let started = Instant::now();
            let Err(e) = run() else { return };
            if started.elapsed() > SUBSCRIPTION_RETRY_MAX {
                retry = SUBSCRIPTION_RETRY_MIN;
            }
            eprintln!("outcome or process exit write failed, retrying in {retry:?}: {e}");
            thread::sleep(retry);
            retry = (retry * 2).min(SUBSCRIPTION_RETRY_MAX);
        }
    });
    Ok(())
}
/// A terminal fully prepared while the previous host still owns its process.
struct Taken {
    id: String,
    closing: Option<HandedClose>,
    live: Live,
    reader: term::Reader,
    replies: Arc<Mutex<Vec<u8>>>,
}
fn take_over(root: &Path) -> io::Result<(local::Stream, Vec<Taken>)> {
    let mut stream = local::Stream::connect(root.join("workbench.sock"))?;
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    send(&mut stream, CONTROL, &Request::Hello { major: MAJOR })?;
    match receive::<Reply>(&mut stream)? {
        Reply::Hello { major: MAJOR, .. } => (),
        other => return Err(io::Error::other(format!("old host refused: {other:?}"))),
    }
    send(&mut stream, CONTROL, &Request::Handoff)?;
    // A host from before handoffs drops the connection at the unknown request.
    let terminals = match receive::<Reply>(&mut stream) {
        Ok(Reply::Handoff { terminals }) => terminals,
        other => {
            return Err(io::Error::other(format!(
                "the running host cannot hand its terminals over: {other:?}"
            )));
        }
    };
    let mut snapshots = vec![];
    for _ in &terminals {
        let mut snapshot = vec![];
        loop {
            match read_frame(&mut stream)? {
                (SNAPSHOT, bytes) => snapshot.extend(bytes),
                (READY, _) => break,
                (kind, _) => return Err(io::Error::other(format!("unexpected frame {kind}"))),
            }
        }
        snapshots.push(snapshot);
    }
    let masters = term::receive_masters(&stream, terminals.len())?;
    let taken = terminals
        .into_iter()
        .zip(snapshots)
        .zip(masters)
        .map(|((handed, snapshot), master)| {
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
            vt.answer_queries(cell.clone())?;
            let reader = master.reader()?;
            let input = Input::start(&master, &handed.id)?;
            Ok(Taken {
                id: handed.id,
                closing: handed.closing,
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
                    title: handed.title,
                    cell,
                    input_at: None,
                    marks: crate::command_marks::Marks::after_handoff(),
                    reports: Default::default(),
                    pwd: String::new(),
                },
                reader,
                replies,
            })
        })
        .collect::<io::Result<Vec<_>>>()?;
    // No ACK yet: failure while preparing the store, watcher or listening socket must
    // leave the old host alive. Dropping this connection makes it resume serving.
    Ok((stream, taken))
}
/// What starting would trip over that does not wait on the old host leaving: an entry
/// where either listening socket goes that is not one.
fn ready_to_take_over(root: &Path) -> io::Result<()> {
    for name in ["workbench.sock", ".sock-start"] {
        if local::at_path(&root.join(name))? == local::AtPath::Other {
            return Err(io::Error::other(format!(
                "not taking over: {name} in the runtime is not this user's socket"
            )));
        }
    }
    Ok(())
}
pub(super) fn serve_runtime(
    root: &Path,
    roots: Vec<(Agent, std::path::PathBuf)>,
    recent_days: u64,
    takeover: bool,
) -> io::Result<()> {
    if !std::sync::LazyLock::force(&BUILD).launch.is_empty() {
        // Every terminal inherits it: say so where whoever started it will look.
        eprintln!(
            "fibo: not started by the window ({:?}); its terminals inherit this. Open the app to start the host itself",
            BUILD.launch
        );
    }
    fibo_platform::fs::secure_dir(root)?;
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
    // The public socket must still reach the old host throughout preparation.
    let pending_socket = root.join(".sock-start");
    if local::at_path(&pending_socket)? == local::AtPath::MySocket {
        fs::remove_file(&pending_socket)?;
    }
    let listener = local::Listener::bind(&pending_socket)?;
    local::restrict(&pending_socket)?;
    let (handoff, taken) = if takeover {
        let (stream, taken) = take_over(root)?;
        (Some(stream), taken)
    } else {
        (None, vec![])
    };
    let kept = taken.iter().map(|t| t.id.clone()).collect();
    let store = Store::begin_startup(root)?;
    let db = store.startup_connection();
    crate::log_index::Index::create_schema(db)?;
    let mut workspace = store.prepare_keeping(&kept)?;
    let instance = uuid::Uuid::new_v4().to_string();
    workspace.outcome_versions = fibo_core::model::OutcomeVersions::begin(instance.clone());
    let mut index = crate::log_index::Index::connect(root, roots)?;
    index.recent_days = recent_days;
    for s in &workspace.agent_sessions {
        if let Some(card) = index.startup_card(db, s.runtime, &s.cli_session_id, &s.transcript)? {
            workspace
                .content
                .insert(s.id.clone(), std::sync::Arc::new(card));
        }
    }
    // Only the working set stays in memory; the store keeps the rest (fibo_core::retention).
    fibo_core::retention::archive(
        &mut workspace,
        fibo_core::content::now(),
        &Default::default(),
    );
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
        exits: None,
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
        title_busy: HashMap::new(),
        screen_busy: HashMap::new(),
        hooks: Default::default(),
        report_back: Default::default(),
        shell_watch: Default::default(),
        reconciled: HashMap::new(),
        workspace,
        terminals: HashMap::new(),
        closed: Default::default(),
        instance,
    }));
    lock(&host)?.myself = Arc::downgrade(&host);
    let weak = Arc::downgrade(&host);
    lock(&host)?.exits = Some(fibo_platform::exit_watch::ExitWatch::new(move |pid| {
        if let Some(host) = weak.upgrade() {
            if let Err(e) = lock(&host).and_then(|mut h| h.agent_exited(pid)) {
                eprintln!("persist Agent exit: {e}");
            }
        }
    })?);
    if let Some(mut stream) = handoff {
        // Recheck after preparation, before the old host can let the PTYs go.
        ready_to_take_over(root)?;
        if local::at_path(&pending_socket)? != local::AtPath::MySocket {
            return Err(io::Error::other("the prepared socket is missing"));
        }
        write_frame(&mut stream, ACK, HANDOFF_TAKEN)?;
        let until = Instant::now() + Duration::from_secs(10);
        while instance_lock.try_lock().is_err() {
            if Instant::now() >= until {
                return Err(io::Error::other(
                    "previous daemon did not release the runtime",
                ));
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    lock(&host)?.store.finish_startup()?;
    // Only the new owner publishes hints other processes use to find it.
    if let Err(e) = pty::announce_host(root) {
        eprintln!("announce host to terminals: {e}");
    }
    if let Err(e) = pty::install_shell_integration(root) {
        eprintln!("install shell integration: {e}");
    }
    wait_log::start(root);
    super::exit_log::start(root);
    for t in taken {
        let pid = t.live.pid;
        let mut guard = lock(&host)?;
        let id = t.id.clone();
        run_live(
            &mut guard,
            &host,
            t.id,
            t.live,
            t.reader,
            t.replies,
            Reaper::Pid(pid),
        );
        if let Some(closing) = t.closing {
            if let Err(error) = resume_closed_terminal(&mut guard, &id, pid, closing) {
                eprintln!("resume close for {id}: {error}");
            }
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
    shell_watch::start(&host)?;
    start_subscription(Arc::clone(&host), index);
    {
        let weak = Arc::downgrade(&host);
        let supervisor = remote::Supervisor::start(root, move || {
            if let Some(host) = weak.upgrade() {
                if let Err(e) = lock(&host).and_then(|mut h| h.remote_changed()) {
                    eprintln!("publish remote status: {e}");
                }
            }
        });
        let mut h = lock(&host)?;
        h.remote = Some(supervisor);
        if let Err(e) = h.remote_changed() {
            eprintln!("publish remote status: {e}");
        }
    }
    // An inherited terminal has no other host by now. A temporarily obstructed
    // public name may delay reconnecting, but must not make this owner exit.
    if takeover {
        retry_runtime(
            "publish workbench socket",
            || fs::rename(&pending_socket, &socket),
            Duration::from_millis(250),
        );
    } else {
        fs::rename(&pending_socket, &socket)?;
    }
    drop(startup_lock);
    eprintln!("fibo listening on {}", socket.display());
    // Serves until the process ends: nothing a client does stops the host.
    let mut index = 0u64;
    loop {
        index += 1;
        let stream = retry_runtime(
            "accept client",
            || listener.accept(),
            Duration::from_millis(100),
        );
        let host = Arc::clone(&host);
        let served = thread::Builder::new().spawn(move || {
            if let Err(e) = serve_client(stream, host, index) {
                if !matches!(
                    e.kind(),
                    io::ErrorKind::UnexpectedEof
                        | io::ErrorKind::BrokenPipe
                        | io::ErrorKind::ConnectionReset
                ) {
                    eprintln!("client disconnected: {e}");
                }
            }
        });
        // No thread for this client drops only its connection, not the host.
        if let Err(e) = served {
            eprintln!("serve client: {e}");
        }
    }
}

/// A failed socket operation must not end the host and hang up the PTYs it owns.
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
                    eprintln!("{action}: recovered after {failed} failures");
                }
                return stream;
            }
            Err(e) => {
                failed += 1;
                // Once per streak, and then rarely: a listener broken for good must not
                // fill the log ten lines a second.
                if failed == 1 || failed.is_multiple_of(600) {
                    eprintln!("{action} failed ({failed} in a row): {e}");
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
