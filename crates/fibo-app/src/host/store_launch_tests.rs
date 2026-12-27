use super::store::{Store, WorktreeStart};
use fibo_core::layout::Layout;
use fibo_core::model::{Edit, Tab, Workspace};
use fibo_core::protocol::{CONTROL, MAJOR, Reply, Request, receive, send};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// A host that launches anything, refuses what `refuse` names (`"pending"`, `"place"`,
/// `"workspace"`), and shows the terminal placed when `shown` says so.
struct Fake {
    connections: AtomicUsize,
    asked: Mutex<Vec<Request>>,
    refuse: &'static [&'static str],
    shown: bool,
}
fn serve(name: &str, refuse: &'static [&'static str], shown: bool) -> (PathBuf, Arc<Fake>) {
    let dir = std::env::temp_dir().join(format!("fibo-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("workbench.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let fake = Arc::new(Fake {
        connections: AtomicUsize::default(),
        asked: Mutex::default(),
        refuse,
        shown,
    });
    let host = Arc::clone(&fake);
    std::thread::spawn(move || {
        // The store's status subscription: held open, never answered.
        let mut watching = Vec::new();
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let _: Request = receive(&mut stream).unwrap();
            let hello = Reply::Hello {
                major: MAJOR,
                instance: "fake".into(),
                build: Default::default(),
            };
            send(&mut stream, CONTROL, &hello).unwrap();
            let mut first = true;
            while let Ok(request) = receive(&mut stream) {
                if matches!(request, Request::WatchRecognition) {
                    watching.push(stream);
                    break;
                }
                if first {
                    host.connections.fetch_add(1, Ordering::Relaxed);
                    first = false;
                }
                let refused = |what| host.refuse.contains(&what);
                let reply = match &request {
                    Request::LaunchTab { .. } | Request::LaunchTaskSplit { .. }
                        if refused("occupied") =>
                    {
                        Reply::Error("待办正在启动".into())
                    }
                    Request::LaunchTab { .. } | Request::LaunchTaskSplit { .. }
                        if refused("atomic") =>
                    {
                        Reply::Error("unsupported request".into())
                    }
                    Request::OpenTerminal { .. } if refused("old") => Reply::Error(
                        "unsupported or invalid request: unknown variant `OpenTerminal`, expected one of `Hello`, `Handoff`".into(),
                    ),
                    Request::OpenTerminal { .. } => Reply::Error("space is closed".into()),
                    // The host chose a suffix because the requested name was taken.
                    Request::NewWorktree { name, .. } => {
                        Reply::Text(format!("/app.worktrees/{name}-2"))
                    }
                    Request::TerminalCwd { id } if id == "original" => {
                        Reply::Cwd("/remote/sub".into())
                    }
                    Request::Launch { .. } => Reply::Workspace(Workspace::default()),
                    Request::LaunchTab { .. } | Request::LaunchTaskSplit { .. } => {
                        Reply::Workspace(placed(true))
                    }
                    Request::Edit {
                        edit: Edit::SetPendingTask { .. },
                        ..
                    } if refused("pending") => Reply::Error("待办不存在".into()),
                    Request::Edit {
                        edit: Edit::CreateTab { .. },
                        ..
                    } if refused("place") => Reply::Error("画面不存在".into()),
                    Request::Edit { .. } => Reply::Workspace(Workspace::default()),
                    Request::Workspace if refused("workspace") => Reply::Error("超时".into()),
                    Request::Workspace => Reply::Workspace(placed(host.shown)),
                    Request::Stop { .. } => Reply::Ok,
                    other => panic!("not asked by a launch: {other:?}"),
                };
                let mut asked = host.asked.lock().unwrap();
                let lose = (refused("lost tab receipt")
                    && matches!(&request, Request::LaunchTab { .. })
                    && !asked.iter().any(|r| matches!(r, Request::LaunchTab { .. })))
                    || (refused("lost worktree receipt")
                        && matches!(&request, Request::NewWorktree { .. }));
                asked.push(request);
                drop(asked);
                if lose {
                    break;
                }
                send(&mut stream, CONTROL, &reply).unwrap();
            }
        }
    });
    (socket, fake)
}
fn placed(shown: bool) -> Workspace {
    let mut w = Workspace::default();
    if shown {
        w.tabs.push(tab());
    }
    w
}
fn tab() -> Tab {
    Tab {
        id: "tab".into(),
        space: "s".into(),
        default_task: None,
        title: "shell".into(),
        layout: Some(Layout::Leaf("new".into())),
    }
}
fn launch(socket: PathBuf, task: Option<&str>, only_start: bool) -> std::io::Result<Reply> {
    let place = Edit::CreateTab {
        tab: Tab {
            default_task: task.map(Into::into),
            ..tab()
        },
    };
    launch_placed(socket, task, only_start.then_some("tab"), place, None)
}

fn launch_placed(
    socket: PathBuf,
    task: Option<&str>,
    start_in: Option<&str>,
    place: Edit,
    worktree: Option<WorktreeStart>,
) -> std::io::Result<Reply> {
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let store = Store::new(socket, tx);
    let request = shell();
    futures::executor::block_on(store.launch(
        None,
        worktree,
        None,
        request,
        place,
        task.map(Into::into),
        start_in.map(Into::into),
        false,
        None,
    ))
    .1
}

fn shell() -> Request {
    Request::Launch {
        id: "new".into(),
        space: "s".into(),
        argv: vec!["/bin/sh".into()],
        cwd: "/tmp".into(),
        cols: 100,
        rows: 30,
        scheme: Default::default(),
        colors: None,
        start: None,
    }
}

#[test]
fn a_worktree_sets_the_directory_without_pinning_a_conversation_name() {
    let (socket, fake) = serve("worktree-title", &[], false);
    let place = Edit::CreateTab {
        tab: Tab {
            title: String::new(),
            ..tab()
        },
    };
    let worktree = WorktreeStart {
        name: "amber-cat".into(),
        base: None,
    };
    launch_placed(socket, None, None, place, Some(worktree)).unwrap();
    let requests = fake.asked.lock().unwrap();
    let [
        Request::NewWorktree { .. },
        Request::Launch { cwd, .. },
        Request::Edit {
            edit: Edit::CreateTab { tab },
            ..
        },
    ] = requests.as_slice()
    else {
        panic!("unexpected worktree launch: {requests:?}");
    };
    assert_eq!(cwd, "/app.worktrees/amber-cat-2");
    assert_eq!(
        tab.title, "",
        "the first agent adopts a tab title as a user rename"
    );
}

/// What the host was asked, by kind, in order.
fn asked(fake: &Fake) -> Vec<&'static str> {
    let kinds = fake.asked.lock().unwrap();
    kinds
        .iter()
        .map(|r| match r {
            Request::Launch { .. } => "launch",
            Request::LaunchTab { .. } => "launch-tab",
            Request::LaunchTaskSplit { .. } => "launch-task-split",
            Request::Edit {
                edit: Edit::SetPendingTask { .. },
                ..
            } => "pending",
            Request::Edit { .. } => "place",
            Request::Workspace => "workspace",
            Request::Stop { id } if id == "new" => "stop",
            other => panic!("{other:?}"),
        })
        .collect()
}

/// #523: the terminal started, putting it in a tab failed, and it ran on with no pane;
/// each retry started one more. It is stopped and the failure still reaches the user.
#[test]
fn a_terminal_that_could_not_be_placed_is_stopped() {
    let (socket, fake) = serve("launch-place-refused", &["place"], false);
    let error = launch(socket, None, false).unwrap_err();
    assert_eq!(error.to_string(), "画面不存在");
    assert_eq!(asked(&fake), ["launch", "place", "workspace", "stop"]);
}

/// A to-do's terminal stops there too when its to-do could not be recorded.
#[test]
fn a_terminal_whose_task_could_not_be_recorded_is_stopped() {
    let (socket, fake) = serve("launch-pending-refused", &["pending"], false);
    assert!(launch(socket, Some("todo"), false).is_err());
    assert_eq!(asked(&fake), ["launch", "pending", "workspace", "stop"]);
}

/// One the host shows in a tab after all (the edit landed, its reply did not) keeps running.
#[test]
fn a_terminal_the_host_shows_placed_is_not_stopped() {
    let (socket, fake) = serve("launch-shown-after-all", &["place"], true);
    assert!(launch(socket, None, false).is_err());
    assert_eq!(asked(&fake), ["launch", "place", "workspace"]);
}

/// One whose placement cannot be checked (the host did not answer) may be in a pane:
/// it keeps running rather than being stopped on a guess.
#[test]
fn a_terminal_whose_placement_is_unknown_is_not_stopped() {
    let (socket, fake) = serve("launch-unknown", &["place", "workspace"], false);
    assert!(launch(socket, None, false).is_err());
    assert_eq!(asked(&fake), ["launch", "place", "workspace"]);
}

/// A launch that went through asks nothing more.
#[test]
fn a_placed_terminal_asks_nothing_more() {
    let (socket, fake) = serve("launch-placed", &[], false);
    assert!(matches!(
        launch(socket, Some("todo"), false),
        Ok(Reply::Workspace(_))
    ));
    assert_eq!(asked(&fake), ["launch", "pending", "place"]);
}

#[test]
fn ordinary_task_start_is_one_request_and_refusal_has_no_second_launch() {
    let (socket, fake) = serve("task-start-occupied", &["occupied"], false);
    assert_eq!(
        launch(socket, Some("todo"), true).unwrap_err().to_string(),
        "待办正在启动"
    );
    assert_eq!(asked(&fake), ["launch-tab"]);
    let asks = fake.asked.lock().unwrap();
    let Request::LaunchTab {
        launch,
        tab,
        task_to_start,
    } = &asks[0]
    else {
        unreachable!()
    };
    assert_eq!(task_to_start.as_deref(), Some("todo"));
    assert_eq!(tab.default_task.as_deref(), Some("todo"));
    assert!(matches!(&**launch, Request::Launch { id, .. } if id == "new"));
}

#[test]
fn task_launch_replays_its_original_slot_after_a_lost_workspace_receipt() {
    let (socket, fake) = serve("task-start-lost-reply", &["lost tab receipt"], false);
    let Reply::Workspace(placed) = launch(socket, Some("todo"), true).unwrap() else {
        panic!()
    };
    assert_eq!(placed.terminal_tab("new").unwrap().id, "tab");
    assert_eq!(asked(&fake), ["launch-tab", "launch-tab"]);
    let asks = fake.asked.lock().unwrap();
    // The reply was lost after the first launch arrived. Type and terminal ID are immutable.
    assert_eq!(
        serde_json::to_value(&asks[0]).unwrap(),
        serde_json::to_value(&asks[1]).unwrap()
    );
}

#[test]
fn a_host_before_atomic_task_start_leaves_the_ordinary_task_request_refused() {
    let (socket, fake) = serve("task-start-old-host", &["atomic"], false);
    assert!(launch(socket, Some("todo"), true).is_err());
    assert_eq!(asked(&fake), ["launch-tab"]);
}

fn split_down() -> Edit {
    Edit::SplitPane {
        target: "original".into(),
        terminal: "new".into(),
        axis: fibo_core::layout::Axis::Down,
        before: false,
        share: 5000,
        forced: true,
    }
}

#[test]
fn a_refused_task_split_never_falls_back_to_starting_an_unplaced_shell() {
    use fibo_core::layout::Axis;
    let (socket, fake) = serve("task-split-old-host", &["atomic"], false);
    assert!(launch_placed(socket, Some("todo"), Some("existing"), split_down(), None).is_err());
    assert_eq!(asked(&fake), ["launch-task-split"]);
    let asks = fake.asked.lock().unwrap();
    assert!(matches!(
        &asks[0],
        Request::LaunchTaskSplit { tab, target, task, axis: Axis::Down, .. }
            if tab == "existing" && target == "original" && task == "todo"
    ));
}

#[test]
fn old_remote_host_explains_where_to_update_without_retrying_the_launch() {
    for (name, refusal, expected) in [
        (
            "old-open",
            &["old"][..],
            "请先在那台电脑上更新 Fibo，再打开远程终端",
        ),
        ("closed-open", &[][..], "space is closed"),
    ] {
        let (socket, fake) = serve(name, refusal, false);
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        let store = Store::new(socket, tx);
        let (_, result, _, stream) = futures::executor::block_on(store.launch(
            None,
            None,
            None,
            shell(),
            Edit::CreateTab { tab: tab() },
            None,
            Some("tab".into()),
            true,
            None,
        ));
        assert_eq!(result.unwrap_err().to_string(), expected);
        assert!(stream.is_none());
        assert!(matches!(
            fake.asked.lock().unwrap().as_slice(),
            [Request::OpenTerminal { .. }]
        ));
    }
}

/// A new forwarded socket is a whole relay session. Follow the desktop's wire
/// through the switch to writable terminal I/O, including the incremental reply.
#[test]
fn remote_tab_and_splits_attach_on_the_launch_stream() {
    use fibo_core::layout::Axis;
    use fibo_core::protocol::RecognitionStatus;
    use std::time::Duration;
    for axis in [None, Some(Axis::Right), Some(Axis::Down)] {
        let socket = std::env::temp_dir().join(format!("fl-{}-{axis:?}", std::process::id()));
        let listener = UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            let mut watchers = vec![];
            let (mut s, open) = loop {
                let (mut s, _) = listener.accept().unwrap();
                s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let _: Request = receive(&mut s).unwrap();
                send(
                    &mut s,
                    CONTROL,
                    &Reply::Hello {
                        major: MAJOR,
                        instance: "far".into(),
                        build: Default::default(),
                    },
                )
                .unwrap();
                match receive::<Request>(&mut s).unwrap() {
                    Request::WatchRecognition => watchers.push(s),
                    Request::BriefAll(_, inner) => break (s, *inner),
                    other => panic!("unexpected first request: {other:?}"),
                }
            };
            let Request::OpenTerminal {
                launch,
                cwd_source,
                place,
                tab,
            } = open
            else {
                panic!("expected one open request");
            };
            assert_eq!(cwd_source.as_deref(), Some("source"));
            assert_eq!(tab, "tab");
            assert!(
                matches!(*launch, Request::Launch { id, cwd, .. } if id == "new" && cwd == "/old")
            );
            match (axis, *place) {
                (None, Edit::CreateTab { tab }) => assert_eq!(tab.id, "tab"),
                (
                    Some(direction),
                    Edit::SplitPane {
                        axis,
                        target,
                        terminal,
                        ..
                    },
                ) => {
                    assert_eq!(axis, direction);
                    assert_eq!(target, "source");
                    assert_eq!(terminal, "new");
                }
                other => panic!("wrong placement: {other:?}"),
            }
            send(&mut s, CONTROL, &Reply::Workspace(placed(true))).unwrap();
            // The host can start the terminal stream without an Attach round trip.
            send(
                &mut s,
                CONTROL,
                &Reply::Attached {
                    writable: true,
                    cols: 80,
                    rows: 24,
                },
            )
            .unwrap();
            use fibo_core::protocol::{READY, SNAPSHOT, write_frame};
            let vt = fibo_core::terminal::Vt::new(80, 24)
                .unwrap()
                .snapshot()
                .unwrap();
            write_frame(&mut s, SNAPSHOT, &vt).unwrap();
            write_frame(&mut s, READY, &[]).unwrap();
            assert!(
                matches!(receive::<Request>(&mut s).unwrap(), Request::Input{bytes,..} if bytes==b"x")
            );
        });
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        let mut store = Store::new(socket.clone(), tx);
        store.observe_instance("far");
        store.set_recognition(
            RecognitionStatus {
                brief: true,
                brief_all: true,
                ..Default::default()
            },
            0,
        );
        let place = match axis {
            None => Edit::CreateTab { tab: tab() },
            Some(axis) => Edit::SplitPane {
                axis,
                target: "source".into(),
                terminal: "new".into(),
                before: false,
                share: 5000,
                forced: true,
            },
        };
        let request = Request::Launch {
            id: "new".into(),
            space: "s".into(),
            argv: vec!["/bin/sh".into()],
            cwd: "/old".into(),
            cols: 80,
            rows: 24,
            scheme: Default::default(),
            colors: None,
            start: None,
        };
        let (instance, reply, error, stream) = futures::executor::block_on(store.launch(
            Some("source".into()),
            None,
            None,
            request,
            place,
            None,
            Some("tab".into()),
            true,
            None,
        ));
        assert_eq!(instance.as_deref(), Some("far"));
        assert!(matches!(reply.unwrap(), Reply::Workspace(_)) && error.is_none());
        let stream = stream.unwrap();
        assert_eq!(stream.1, "far");
        let (wake, _rx) = futures::channel::mpsc::unbounded();
        let connection =
            crate::connection::Connection::on_stream(&socket, "new", true, wake, Some(stream));
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while connection.state.lock().unwrap().vt.is_none() {
            assert!(std::time::Instant::now() < end, "screen never arrived");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(connection.state.lock().unwrap().writable);
        connection
            .send(Request::Input {
                bytes: b"x".to_vec(),
                lossy: false,
            })
            .unwrap();
        server.join().unwrap();
        std::fs::remove_file(socket).unwrap();
    }
}

fn launch_remote_worktree(socket: PathBuf) -> std::io::Result<Reply> {
    let place = Edit::CreateTab {
        tab: Tab {
            title: String::new(),
            ..tab()
        },
    };
    let tree = WorktreeStart {
        name: "amber-cat".into(),
        base: None,
    };
    crate::attach::as_far(&socket, || {
        launch_placed(socket.clone(), None, None, place, Some(tree))
    })
}

#[test]
fn remote_worktree_launch_places_the_tab_on_the_same_connection() {
    let (socket, fake) = serve("far-worktree", &[], false);
    launch_remote_worktree(socket).unwrap();
    assert_eq!(fake.connections.load(Ordering::Relaxed), 1);
    let requests = fake.asked.lock().unwrap();
    let [
        Request::NewWorktree { .. },
        Request::LaunchTab {
            launch,
            tab,
            task_to_start: None,
        },
    ] = requests.as_slice()
    else {
        panic!("unexpected worktree launch: {requests:?}");
    };
    assert!(tab.title.is_empty());
    assert!(
        matches!(&**launch, Request::Launch { id, cwd, .. } if id == "new" && cwd == "/app.worktrees/amber-cat-2")
    );
}

#[test]
fn remote_worktree_creation_is_never_replayed_or_guessed_after_a_lost_reply() {
    let (socket, fake) = serve("far-worktree-lost", &["lost worktree receipt"], false);
    assert!(launch_remote_worktree(socket).is_err());
    assert!(matches!(
        fake.asked.lock().unwrap().as_slice(),
        [Request::NewWorktree { .. }]
    ));
}

#[test]
fn another_remote_task_run_still_records_the_pending_task() {
    let (socket, fake) = serve("far-another", &[], false);
    crate::attach::as_far(&socket, || launch(socket.clone(), Some("todo"), false)).unwrap();
    assert_eq!(asked(&fake), ["launch", "pending", "place"]);
    assert_eq!(fake.connections.load(Ordering::Relaxed), 1);
}

#[test]
fn remote_resume_keeps_the_original_command_and_does_not_attach_a_writer() {
    use fibo_core::model::{Agent, AgentStart};
    let (socket, fake) = serve("far-resume", &["lost tab receipt"], false);
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let store = Store::new(socket.clone(), tx);
    let mut request = shell();
    if let Request::Launch { argv, start, .. } = &mut request {
        *argv = vec!["codex".into(), "resume".into(), "cli-session".into()];
        *start = Some(AgentStart::resuming(Agent::Codex, "cli-session"));
    }
    let (_, reply, _, stream) = crate::attach::as_far(&socket, || {
        futures::executor::block_on(store.launch(
            None,
            None,
            None,
            request.clone(),
            Edit::CreateTab { tab: tab() },
            None,
            None,
            false,
            Some("fake".into()),
        ))
    });
    assert!(matches!(reply.unwrap(), Reply::Workspace(_)));
    assert!(stream.is_none());
    assert_eq!(asked(&fake), ["launch-tab", "launch-tab"]);
    for ask in fake.asked.lock().unwrap().iter() {
        let Request::LaunchTab {
            launch,
            tab,
            task_to_start: None,
        } = ask
        else {
            panic!()
        };
        assert_eq!(tab.id, "tab");
        assert_eq!(
            serde_json::to_value(&**launch).unwrap(),
            serde_json::to_value(&request).unwrap()
        );
    }
}

#[test]
fn remote_unguarded_launch_never_retries_an_atomic_refusal_as_an_unplaced_shell() {
    let (socket, fake) = serve("remote-tab-refused", &["atomic"], false);
    let result = crate::attach::as_far(&socket, || launch(socket.clone(), None, false));
    assert_eq!(asked(&fake), ["launch-tab"]);
    assert_eq!(result.unwrap_err().to_string(), "unsupported request");
}

#[test]
fn remote_command_split_reads_launches_and_places_on_one_link_without_taking_input() {
    let (socket, fake) = serve("far-command-split", &[], false);
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let store = Store::new(socket.clone(), tx);
    let (_, reply, _, stream) = crate::attach::as_far(&socket, || {
        futures::executor::block_on(store.launch(
            Some("original".into()),
            None,
            None,
            shell(),
            split_down(),
            None,
            None,
            false,
            Some("fake".into()),
        ))
    });
    assert!(matches!(reply.unwrap(), Reply::Workspace(_)));
    assert!(stream.is_none());
    assert_eq!(fake.connections.load(Ordering::Relaxed), 1);
    assert!(matches!(
        fake.asked.lock().unwrap().as_slice(),
        [Request::TerminalCwd { .. }, Request::Launch { cwd, .. },
         Request::Edit { edit: Edit::SplitPane { target, .. }, .. }]
            if cwd == "/remote/sub" && target == "original"
    ));
}

#[test]
fn an_agent_launch_and_its_worktree_never_follow_a_reused_socket() {
    let (socket, fake) = serve("agent-instance", &[], false);
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let mut store = Store::new(socket, tx);
    store.observe_instance("chosen");
    for worktree in [None, Some(WorktreeStart::default())] {
        let request = Request::Launch {
            id: "new".into(),
            space: "s".into(),
            argv: vec!["chosen-shell".into(), "chosen-cli --only-there".into()],
            cwd: "/tmp".into(),
            cols: 100,
            rows: 30,
            scheme: Default::default(),
            colors: None,
            start: None,
        };
        let (_, reply, _, _) = futures::executor::block_on(store.launch(
            Some("original".into()),
            worktree,
            None,
            request,
            Edit::CreateTab { tab: tab() },
            None,
            None,
            false,
            Some("chosen".into()),
        ));
        assert_eq!(
            reply.unwrap_err().to_string(),
            t!("后台连接已更换，请重新打开后再试")
        );
    }
    assert!(fake.asked.lock().unwrap().is_empty());
}
