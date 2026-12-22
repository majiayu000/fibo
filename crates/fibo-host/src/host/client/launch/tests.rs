use super::*;
use std::sync::mpsc;

fn fixture() -> (Shared, std::path::PathBuf) {
    let (host, root) = crate::host::tests::fixture();
    let host = Arc::new(Mutex::new(host));
    add_space(&host, "s", &root);
    (host, root)
}

fn add_space(shared: &Shared, id: &str, root: &Path) {
    crate::host::client::dispatch(
        shared,
        Request::Edit {
            request: None,
            edit: Edit::AddSpace(Space {
                id: id.into(),
                name: id.into(),
                cwd: root.to_string_lossy().into_owned(),
            }),
        },
    )
    .unwrap();
}

fn launch(root: &Path, tab: bool) -> Request {
    let request = Request::Launch {
        id: "one".into(),
        space: "s".into(),
        // The current test executable, selecting no tests, exits on every host OS.
        argv: vec![
            std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            "--exact".into(),
            "__empty_child".into(),
        ],
        cwd: root.to_string_lossy().into_owned(),
        cols: 80,
        rows: 24,
        scheme: Default::default(),
        colors: None,
        start: None,
    };
    if tab {
        Request::LaunchTab {
            launch: Box::new(request),
            tab: fibo_core::model::Tab {
                id: "tab".into(),
                space: "s".into(),
                default_task: None,
                title: String::new(),
                layout: Some(fibo_core::layout::Layout::Leaf("one".into())),
            },
            task_to_start: None,
        }
    } else {
        request
    }
}

#[test]
fn a_restarted_host_does_not_replay_an_interrupted_worktree_open() {
    let (host, root) = fixture();
    let request = RequestId {
        client: "open:device:fixture".into(),
        id: "interrupted-worktree".into(),
    };
    {
        let mut host = lock(&host).unwrap();
        host.store
            .started(NamedWrite::new(&request, ("open", true, "fixture fingerprint")).unwrap())
            .unwrap();
    }
    // Voluntary handoff cannot strand a checkout between Git and PTY launch.
    let checkout = PHONE_WORKTREE.lock().unwrap();
    let (old, candidate) = local::Stream::pair().unwrap();
    drop(candidate);
    let err = super::super::hand_over_until(old, &host, Instant::now()).unwrap_err();
    drop(checkout);
    assert_eq!(err.kind(), io::ErrorKind::TimedOut, "{err}");
    // An actual crash is still possible and must not rerun the checkout.
    lock(&host).unwrap().store = Store::open(&root).unwrap().0;
    assert!(dispatch(
        &host,
        Request::RemoteOpenWorktree {
            request: request.clone(),
            fingerprint: "different checkout".into(),
            launch: None,
            name: "another".into(),
        }
    )
    .unwrap_err()
    .to_string()
    .contains("请求号"));
    let reply = dispatch(
        &host,
        Request::RemoteOpenWorktree {
            request,
            fingerprint: "fixture fingerprint".into(),
            launch: None,
            name: "fixture".into(),
        },
    )
    .unwrap();
    assert!(matches!(reply, Reply::RemoteOpenInterrupted), "{reply:?}");

    let db = rusqlite::Connection::open(root.join("workbench.sqlite")).unwrap();
    for old in ["\0started", "\0worktree retained:original failure"] {
        db.execute(
            "INSERT INTO requests VALUES('open:device:fixture',?1,unixepoch(),?2)",
            rusqlite::params![format!("old-{}", old.len()), old],
        )
        .unwrap();
        let lookup = Request::RemoteOpenWorktree {
            request: RequestId {
                client: "open:device:fixture".into(),
                id: format!("old-{}", old.len()),
            },
            fingerprint: "cannot verify the checkout".into(),
            launch: None,
            name: "fixture".into(),
        };
        assert!(matches!(
            dispatch(&host, lookup),
            Ok(Reply::RemoteOpenInterrupted)
        ));
    }
    drop(db);
    drop(host);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_failed_spawn_records_only_a_standalone_start_and_replays_its_error() {
    for tab in [true, false] {
        let (host, root) = fixture();
        let error = dispatch_with(&host, launch(&root, tab), |_, _, _, _, _, _, _| {
            Err(io::Error::other("fixture: spawn refused"))
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "fixture: spawn refused");
        let guard = lock(&host).unwrap();
        assert!(guard.terminals.is_empty());
        assert!(guard.terminal_tokens.is_empty());
        assert!(guard.workspace.tabs.is_empty());
        if tab {
            assert!(guard.workspace.terminals.is_empty());
        } else {
            let row = &guard.workspace.terminals[0];
            assert_eq!(row.state, ProcessState::Failed);
            assert_eq!(row.pid, None);
        }
        drop(guard);
        if !tab {
            assert_eq!(
                dispatch_with(&host, launch(&root, tab), |_, _, _, _, _, _, _| panic!(
                    "spawned twice"
                ))
                .unwrap_err()
                .to_string(),
                error.to_string()
            );
        }
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn a_blocked_spawn_allows_reads_and_edits_without_replaying_the_child() {
    let (host, root) = fixture();
    let (entered, entering) = mpsc::channel();
    let (release, released) = mpsc::channel();
    std::thread::scope(|scope| {
        let request = launch(&root, true);
        let h = &host;
        let first = scope.spawn(move || {
            dispatch_with(
                h,
                request,
                move |argv, cwd, cols, rows, id, colors, token| {
                    entered.send(()).unwrap();
                    released
                        .recv_timeout(Duration::from_secs(10))
                        .map_err(io::Error::other)?;
                    pty::spawn_with_token(argv, cwd, cols, rows, id, colors, token)
                },
            )
        });
        entering.recv_timeout(Duration::from_secs(10)).unwrap();
        let replay = scope.spawn(|| {
            dispatch_with(&host, launch(&root, true), |_, _, _, _, _, _, _| {
                panic!("spawned twice")
            })
        });
        let Reply::Workspace(before) =
            crate::host::client::dispatch(&host, Request::Workspace).unwrap()
        else {
            panic!("expected workspace")
        };
        assert!(
            before.terminals.is_empty(),
            "tab is atomic with successful spawn"
        );
        add_space(&host, "unrelated", &root);
        release.send(()).unwrap();
        first.join().unwrap().unwrap();
        replay.join().unwrap().unwrap();
        let guard = lock(&host).unwrap();
        assert_eq!(guard.workspace.terminals.len(), 1);
        assert!(guard.terminal_tokens.contains_key("one"));
        assert_eq!(guard.workspace.tabs.len(), 1);
        assert!(guard.workspace.spaces.iter().any(|s| s.id == "unrelated"));
    });
    // Keep the last strong reference here. A Weak can already report zero while
    // a pump thread is still dropping the SQLite handles (Windows sharing violation).
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while Arc::strong_count(&host) != 1 {
        assert!(
            std::time::Instant::now() < until,
            "child still holds its store"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(Arc::into_inner(host).expect("fixture still shared"));
    loop {
        match fs::remove_dir_all(&root) {
            Ok(()) => break,
            Err(error)
                if cfg!(windows)
                    && error.raw_os_error() == Some(32)
                    && std::time::Instant::now() < until =>
            {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(error) => panic!("removing closed host fixture: {error}"),
        }
    }
}

#[test]
fn a_rejected_final_commit_reaps_the_started_child() {
    for placed in [false, true] {
        let (host, root) = fixture();
        let mut pid = None;
        let error = dispatch_with(
            &host,
            launch(&root, placed),
            |_, cwd, cols, rows, id, colors, token| {
                // Injection at the spawn boundary: the next write is Running, not Starting.
                host.try_lock()
                    .expect("spawn holds the host lock")
                    .store
                    .refuse_next_commit();
                let shell = fibo_platform::shell::interactive();
                let pair = pty::spawn_with_token(
                    &fibo_platform::shell::stay(&shell),
                    cwd,
                    cols,
                    rows,
                    id,
                    colors,
                    token,
                )?;
                pid = Some(pair.0.id() as i32);
                Ok(pair)
            },
        )
        .unwrap_err();
        let guard = lock(&host).unwrap();
        assert!(guard.terminals.is_empty());
        assert!(guard.terminal_tokens.is_empty());
        assert!(guard.workspace.tabs.is_empty());
        if placed {
            assert!(guard.workspace.terminals.is_empty());
        } else {
            let row = &guard.workspace.terminals[0];
            assert_eq!(row.error.as_deref(), Some(error.to_string().as_str()));
            assert_eq!(row.state, ProcessState::Failed);
            assert_eq!(row.pid, None);
        }
        assert!(!fibo_platform::process::exists(pid.unwrap()));
        drop(guard);
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }
}
