//! The phone opens tabs on an isolated daemon with a real PTY and SQLite store.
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
