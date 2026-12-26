//! Desktop and phone open tabs and splits on an isolated daemon with a real PTY and SQLite store.
#[path = "remote_v2/common.rs"]
mod common;

use common::{Host, Remote};
use fibo_core::{
    model::{Edit, ProcessState, Space},
    protocol::Request,
};
use rusqlite::Connection;
use serde_json::json;

#[test]
fn a_rejected_tab_leaves_no_process_or_terminal_and_the_request_can_retry() {
    let h = Host::start();
    h.call(Request::Edit {
        request: None,
        edit: Edit::AddSpace(Space {
            id: "quiet".into(),
            name: "Quiet fixture".into(),
            cwd: h.root.to_string_lossy().into_owned(),
        }),
    })
    .unwrap();
    h.call(Request::Edit {
        request: None,
        edit: Edit::SetSpaceQuiet {
            id: "quiet".into(),
            quiet: true,
        },
    })
    .unwrap();
    let db = Connection::open(h.root.join("workbench.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject_tab BEFORE INSERT ON tabs
         BEGIN SELECT RAISE(ABORT, 'test tab write failed'); END;",
    )
    .unwrap();
    let mut remote = Remote::open(&h, None, &[]);
    let open = json!({"op":"open", "request":"transaction", "space":"quiet"});
    let error = remote.error(open.clone());
    assert!(error.contains("test tab write failed"), "{error}");
    let before = h.workspace();
    eprintln!(
        "rejected tab: listed terminals {:?}, quiet {}",
        before
            .terminals
            .iter()
            .map(|t| (&t.id, t.pid))
            .collect::<Vec<_>>(),
        before.space_quiet("quiet")
    );
    assert!(before.tabs.is_empty());
    assert!(before.terminals.is_empty(), "a failed open left a terminal");
    assert!(before.space_quiet("quiet"), "a failed open woke its space");
    let rows: i64 = db
        .query_row("SELECT count(*) FROM terminals", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 0, "a failed open left a terminal in SQLite");
    let receipts: i64 = db
        .query_row("SELECT count(*) FROM open_requests", [], |row| row.get(0))
        .unwrap();
    assert_eq!(receipts, 0, "the reverted terminal has no success receipt");

    db.execute_batch("DROP TRIGGER reject_tab").unwrap();
    let opened = remote.ok(open.clone());
    let w = h.workspace();
    assert!(!w.space_quiet("quiet"));
    assert_eq!(w.tabs.len(), 1);
    assert_eq!(w.terminals.len(), 1);
    let terminal = &w.terminals[0];
    assert!(terminal.pid.is_some());
    assert_eq!(terminal.state, ProcessState::Running);
    assert_eq!(opened["terminal"], terminal.id);
    assert_eq!(opened["tab"], w.tabs[0].id);
    assert_eq!(
        w.tab_terminals(&w.tabs[0].id).as_slice(),
        std::slice::from_ref(&terminal.id)
    );
    assert_eq!(remote.ok(open), opened);
    assert_eq!(h.workspace().terminals[0].pid, terminal.pid);
    let receipt: (String, String) = db
        .query_row(
            "SELECT terminal,fingerprint FROM open_requests",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(receipt.0, terminal.id);
    assert_eq!(receipt.1.len(), 64);
    assert!(receipt.1.bytes().all(|byte| byte.is_ascii_hexdigit()));
    eprintln!(
        "retry and replay: terminal {} placed in {}",
        terminal.id, w.tabs[0].id
    );
}

#[test]
fn failed_commit_reaps_the_child_that_launched_before_the_sqlite_write() {
    use fibo_core::{layout::Layout, model::Tab};
    use std::fs;
    use std::thread;
    use std::time::{Duration, Instant};

    let h = Host::start();
    let db = Connection::open(h.root.join("workbench.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject_tab BEFORE INSERT ON tabs
         BEGIN SELECT RAISE(ABORT, 'test tab write failed'); END;
         BEGIN IMMEDIATE;",
    )
    .unwrap();
    let started = h.root.join("child-pid");
    let launch = Request::Launch {
        id: "child".into(),
        space: "s".into(),
        argv: vec![
            "/bin/sh".into(),
            "-c".into(),
            r#"printf '%s' "$$" > "$1"; exec /bin/sleep 30"#.into(),
            "f05".into(),
            started.to_string_lossy().into_owned(),
        ],
        cwd: h.root.to_string_lossy().into_owned(),
        cols: 80,
        rows: 24,
        scheme: Default::default(),
        colors: None,
        start: None,
    };
    let tab = Tab {
        id: "child-tab".into(),
        space: "s".into(),
        default_task: None,
        title: String::new(),
        layout: Some(Layout::Leaf("child".into())),
    };
    let (pid, at) = thread::scope(|scope| {
        let reply = scope.spawn(|| {
            h.call(Request::LaunchTab {
                launch: Box::new(launch),
                tab,
                task_to_start: None,
            })
        });
        let deadline = Instant::now() + Duration::from_secs(4);
        let identity = loop {
            if let Ok(pid) = fs::read_to_string(&started)
                .and_then(|text| text.parse::<u32>().map_err(std::io::Error::other))
            {
                if let Some(at) = fibo_platform::inspect::started_micros(pid) {
                    break (pid, at);
                }
            }
            assert!(Instant::now() < deadline, "PTY child never started");
            thread::sleep(Duration::from_millis(20));
        };
        db.execute_batch("ROLLBACK").unwrap();
        let error = reply.join().unwrap().unwrap_err();
        assert!(
            error.to_string().contains("test tab write failed"),
            "{error}"
        );
        identity
    });
    let still_running = fibo_platform::inspect::started_micros(pid) == Some(at);
    eprintln!("rollback after child {pid} started: exact process still exists={still_running}");
    assert!(!still_running, "the child survived rollback");
    let w = h.workspace();
    assert!(w.terminals.is_empty() && w.tabs.is_empty());
}

#[test]
fn an_ordinary_task_split_and_the_phone_share_one_start() {
    use fibo_core::{
        agent::Agent,
        layout::{Axis, Layout},
        model::{AgentStart, Tab, Task},
    };

    let h = Host::start();
    let edit = |edit| {
        h.call(Request::Edit {
            request: None,
            edit,
        })
        .unwrap()
    };
    edit(Edit::AddTask(Task {
        id: "todo".into(),
        space: "s".into(),
        title: "Check output".into(),
        description: String::new(),
        acceptance: vec![],
        agent: Agent::Codex,
    }));
    let launch = |id: &str, marker: &str, start| Request::Launch {
        id: id.into(),
        space: "s".into(),
        argv: vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("echo {marker}; exec /bin/sleep 60"),
        ],
        cwd: h.root.to_string_lossy().into_owned(),
        cols: 80,
        rows: 24,
        scheme: Default::default(),
        colors: None,
        start,
    };
    h.call(Request::LaunchTab {
        launch: Box::new(launch("original", "ORIGINAL", None)),
        tab: Tab {
            id: "existing".into(),
            space: "s".into(),
            default_task: Some("todo".into()),
            title: "Existing work".into(),
            layout: Some(Layout::Leaf("original".into())),
        },
        task_to_start: None,
    })
    .unwrap();
    h.wait_screen("original", "ORIGINAL");
    let start = |id: &str, tab: &str| Request::LaunchTaskSplit {
        launch: Box::new(launch(
            id,
            "TASK_SPLIT",
            Some(AgentStart::new(Agent::Codex, None)),
        )),
        tab: tab.into(),
        target: "original".into(),
        axis: Axis::Down,
        task: "todo".into(),
    };

    assert!(h.call(start("stale", "old-tab")).is_err());
    assert_eq!(h.workspace().tab_terminals("existing"), ["original"]);
    assert_eq!(h.workspace().terminals.len(), 1);

    let first = start("winner", "existing");
    h.call(first.clone()).unwrap();
    h.wait_screen("winner", "TASK_SPLIT");
    let workspace = h.workspace();
    let winner = workspace
        .terminals
        .iter()
        .find(|t| t.id == "winner")
        .unwrap();
    assert!(winner.pid.is_some());
    assert_eq!(workspace.terminal_task("winner").unwrap().id, "todo");
    assert!(workspace.agent_starts.contains_key("winner"));
    assert_eq!(workspace.tab_terminals("existing"), ["original", "winner"]);
    assert!(matches!(
        workspace.tabs[0].layout,
        Some(Layout::Split {
            axis: Axis::Down,
            ..
        })
    ));

    let other = h.call(start("second-window", "existing")).unwrap_err();
    assert!(
        other.to_string().contains("已有对话在启动或运行"),
        "{other}"
    );
    let mut phone = Remote::open(&h, None, &[]);
    let phone_error = phone.error(json!({"op":"open", "task":"todo", "request":"phone-lost"}));
    assert!(
        phone_error.contains("已有对话在启动或运行"),
        "{phone_error}"
    );
    h.call(first).unwrap();
    let replayed = h.workspace();
    let pids: Vec<_> = replayed.terminals.iter().map(|t| t.pid.unwrap()).collect();
    assert_eq!(pids.len(), 2);
    assert!(pids.contains(&winner.pid.unwrap()));
    assert_eq!(replayed.tab_terminals("existing"), ["original", "winner"]);
    eprintln!("existing tab kept its original PTY and one task split; replay returned PID {:?}, second window and phone refused", winner.pid);
}

#[test]
fn desktop_open_inherits_once_and_replays_only_the_same_placed_shell() {
    use fibo_core::{
        layout::{Axis, Layout},
        model::Tab,
        protocol::Reply,
    };
    use std::fs;

    let h = Host::start_empty(|_| ());
    let root = h.root.canonicalize().unwrap();
    let project = root.join("project");
    let nested = project.join("nested");
    fs::create_dir_all(&nested).unwrap();
    let edit = |edit| {
        h.call(Request::Edit {
            request: None,
            edit,
        })
        .unwrap()
    };
    for (id, path) in [("s", &root), ("child", &project), ("deep", &nested)] {
        edit(Edit::AddSpace(Space {
            id: id.into(),
            name: id.into(),
            cwd: path.to_string_lossy().into_owned(),
        }));
    }
    let open = |id: &str, tab: &str, split: Option<Axis>| {
        let place = match split {
            Some(axis) => Edit::SplitPane {
                target: "source".into(),
                terminal: id.into(),
                axis,
                before: false,
                share: 5000,
                forced: true,
            },
            None => Edit::CreateTab {
                tab: Tab {
                    id: tab.into(),
                    space: "s".into(),
                    default_task: None,
                    title: String::new(),
                    layout: Some(Layout::Leaf(id.into())),
                },
            },
        };
        let script = if id == "source" {
            "cd project/nested && echo IN_NESTED; while [ ! -f ../../back ]; do sleep 0.05; done; cd ../.. && echo IN_ROOT; exec /bin/sleep 60"
        } else {
            r#"case "$PWD" in */project/nested) echo IN_CHILD ;; esac; exec /bin/sleep 60"#
        };
        Request::OpenTerminal {
            launch: Box::new(Request::Launch {
                id: id.into(),
                space: "s".into(),
                argv: vec!["/bin/sh".into(), "-c".into(), script.into()],
                cwd: root.to_string_lossy().into_owned(),
                cols: 80,
                rows: 24,
                scheme: Default::default(),
                colors: None,
                start: None,
            }),
            cwd_source: (id != "source").then(|| "source".into()),
            place: Box::new(place),
            tab: tab.into(),
        }
    };
    h.call(open("source", "main", None)).unwrap();
    h.wait_screen("source", "IN_NESTED");
    let new_tab = open("new", "fresh", None);
    let split = open("right", "main", Some(Axis::Right));
    assert!(h.call(open("wrong", "missing", Some(Axis::Down))).is_err());
    assert_eq!(h.workspace().terminals.len(), 1);
    let Reply::WorkspaceDelta(base) = h
        .call(Request::BriefAll(None, Box::new(Request::Workspace)))
        .unwrap()
    else {
        panic!("missing baseline");
    };
    // No second client request should be needed to attach after the edit.
    use fibo_core::protocol::{read_frame, receive_reply, send, send_client_hello, CONTROL, READY};
    let connect = || {
        let mut stream = fibo_platform::local::Stream::connect(&h.socket()).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        send_client_hello(&mut stream).unwrap();
        receive_reply(&mut stream).unwrap();
        stream
    };
    let mut writer = connect();
    send(
        &mut writer,
        CONTROL,
        &Request::BriefAll(Some(base.stamp), Box::new(new_tab.clone())),
    )
    .unwrap();
    let Reply::WorkspaceDelta(delta) = receive_reply(&mut writer).unwrap() else {
        panic!("missing incremental receipt");
    };
    assert_eq!(delta.base.as_ref(), Some(&base.stamp));
    assert!(matches!(
        receive_reply(&mut writer).unwrap(),
        Reply::Attached { writable: true, .. }
    ));
    while read_frame(&mut writer).unwrap().0 != READY {}
    let mut replay = connect();
    send(&mut replay, CONTROL, &new_tab).unwrap();
    receive_reply(&mut replay).unwrap();
    assert!(matches!(
        receive_reply(&mut replay).unwrap(),
        Reply::Attached {
            writable: false,
            ..
        }
    ));
    drop(replay);
    h.call(split.clone()).unwrap();
    let w = h.workspace();
    assert_eq!(w.terminal_tab("new").unwrap().space, "deep");
    assert_eq!(w.terminal_tab("right").unwrap().space, "s");
    assert_eq!(w.tab_terminals("main"), ["source", "right"]);
    assert!(!w.pending_tasks.contains_key("right"));
    for id in ["new", "right"] {
        let t = w.terminals.iter().find(|t| t.id == id).unwrap();
        assert_eq!(std::path::Path::new(&t.cwd), nested);
        h.wait_screen(id, "IN_CHILD");
    }
    fs::write(root.join("back"), "").unwrap();
    h.wait_screen("source", "IN_ROOT");
    h.call(new_tab).unwrap();
    h.call(split.clone()).unwrap();
    assert_eq!(h.workspace().terminals, w.terminals);
    assert_eq!(h.workspace().tabs, w.tabs);
    assert!(h.call(open("right", "main", Some(Axis::Down))).is_err());
    edit(Edit::ClosePane {
        terminal: "right".into(),
    });
    assert!(h.call(split).is_err(), "a closed pane must not reopen");
    assert_eq!(h.workspace().tab_terminals("main"), ["source"]);
}
