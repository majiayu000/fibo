//! Another desktop typing into this machine's terminal over `fibo remote` (multi-machine
//! step 2, docs/multi-machine/spec.md): raw input lands once, and its echo comes back fast.
#[path = "support/tied.rs"]
mod tied;
use base64::Engine;
use fibo_core::{model::*, protocol::*};
use fibo_remote::client::Client;
use fibo_remote::protocol::{Hello, Op, StreamBody};
use serde_json::{json, Value};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tied::SpawnTied;

const T: Duration = Duration::from_secs(10);

/// A host of its own with one terminal running `script`.
struct Machine {
    child: tied::Tied,
    root: PathBuf,
}
impl Machine {
    fn start(script: &str) -> Self {
        let root = std::env::temp_dir().join(format!("kl-rt-{}", uuid::Uuid::new_v4().simple()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_fibo"))
            .args(["serve", "--runtime"])
            .arg(&root)
            .env("MOORING_REMOTE_EXE", env!("CARGO_BIN_EXE_fibo"))
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn_tied()
            .unwrap();
        let socket = root.join("workbench.sock");
        let until = Instant::now() + Duration::from_secs(30);
        while rpc(&socket, &Request::Workspace).is_err() {
            assert!(Instant::now() < until, "host never listened");
            std::thread::sleep(Duration::from_millis(20));
        }
        let space = Edit::AddSpace(Space {
            id: "s".into(),
            name: "Tests".into(),
            cwd: "/tmp".into(),
        });
        rpc(
            &socket,
            &Request::Edit {
                request: None,
                edit: space,
            },
        )
        .unwrap();
        let launch = Request::Launch {
            id: "far".into(),
            space: "s".into(),
            argv: vec!["/bin/sh".into(), "-c".into(), script.into()],
            cwd: "/tmp".into(),
            cols: 120,
            rows: 30,
            scheme: Default::default(),
            colors: None,
            start: None,
        };
        rpc(&socket, &launch).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        Self { child, root }
    }
    fn remote(&self) -> Vec<String> {
        vec![
            env!("CARGO_BIN_EXE_fibo").into(),
            "remote".into(),
            "--stdio".into(),
            "--runtime".into(),
            self.root.to_string_lossy().into_owned(),
        ]
    }
}
impl Drop for Machine {
    fn drop(&mut self) {
        let _ = rpc(
            &self.root.join("workbench.sock"),
            &Request::Stop { id: "far".into() },
        );
        self.child.kill_tree();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn connect(argv: &[String]) -> Client {
    let c = Client::spawn(argv).unwrap();
    let hello = Op::Hello {
        version: Some(fibo_remote::protocol::VERSION),
        client: Some("desk-1".into()),
    };
    let hello: Hello = serde_json::from_value(c.request(hello, T).unwrap()).unwrap();
    assert!(hello.ops.iter().any(|o| o == "input"), "{:?}", hello.ops);
    c
}
fn input(text: &str, request: Option<&str>) -> Op {
    Op::Input {
        terminal: "far".into(),
        data: base64::engine::general_purpose::STANDARD.encode(text),
        request: request.map(str::to_owned),
    }
}

#[test]
fn typed_input_lands_once_even_when_sent_again() {
    let typed = std::env::temp_dir().join(format!("kl-typed-{}", uuid::Uuid::new_v4().simple()));
    let m = Machine::start(&format!("stty -echo; exec cat >> '{}'", typed.display()));
    let first = connect(&m.remote());
    first.request(input("one\r", Some("k1")), T).unwrap();
    drop(first);
    let confirm = |key: &str, data: &str| {
        rpc(
            &m.root.join("workbench.sock"),
            &Request::ConfirmInput {
                request: RequestId {
                    client: "remote:desk-1".into(),
                    id: key.into(),
                },
                inner: Box::new(Request::SendInput {
                    id: "far".into(),
                    bytes: data.as_bytes().to_vec(),
                }),
            },
        )
    };
    assert!(matches!(confirm("k1", "one\r"), Ok(Reply::Ok)));
    assert!(confirm("k1", "changed\r").is_err());
    assert!(confirm("k2", "changed\r").is_err());
    let again = connect(&m.remote());
    assert!(again.request(input("changed\r", Some("k1")), T).is_err());
    again.request(input("one\r", Some("k1")), T).unwrap();
    // Arrows and control keys go as the emulator encoded them.
    again.request(input("two\x1b[D\r", Some("k2")), T).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let text = std::fs::read_to_string(&typed).unwrap();
    let _ = std::fs::remove_file(&typed);
    assert!(!text.contains("changed"), "{text:?}");
    assert_eq!(text.matches("one").count(), 1, "{text:?}");
    assert!(text.contains("two\x1b[D"), "{text:?}");
    let empty = again.request(input("", None), T).unwrap_err();
    assert!(empty.to_string().contains("1 字节"), "{empty}");
}

/// Key to echo, measured: `MOORING_LATENCY_CMD` (a JSON argv that speaks the remote
/// protocol to a machine with a terminal `far` running `cat`, e.g. over ssh) or, without
/// it, a host on this machine. Prints p50/p95/max; `MOORING_LATENCY_P95_MS` asserts.
#[test]
#[ignore = "measurement: cargo test -p fibo-host --test remote_typing -- --ignored --nocapture"]
fn key_echo_latency() {
    let local;
    let argv: Vec<String> = match std::env::var("MOORING_LATENCY_CMD") {
        Ok(json) => serde_json::from_str(&json).unwrap(),
        Err(_) => {
            local = Machine::start("exec cat > /dev/null");
            local.remote()
        }
    };
    let client = connect(&argv);
    let seen = Arc::new((Mutex::new(String::new()), Condvar::new()));
    let on = {
        let seen = Arc::clone(&seen);
        move |body: StreamBody| {
            let b64 = base64::engine::general_purpose::STANDARD;
            let bytes = match body {
                StreamBody::Screen { vt, .. } | StreamBody::Output { vt } => {
                    b64.decode(vt).unwrap_or_default()
                }
                _ => return,
            };
            seen.0
                .lock()
                .unwrap()
                .push_str(&String::from_utf8_lossy(&bytes));
            seen.1.notify_all();
        }
    };
    client
        .stream(
            Op::Watch {
                terminal: "far".into(),
                take: false,
            },
            on,
            T,
        )
        .unwrap();
    let mut took = Vec::new();
    for i in 0..100 {
        let marker = format!("q{i}z");
        let at = Instant::now();
        client
            .request(
                input(&marker, Some(&format!("lat-{i}-{}", std::process::id()))),
                T,
            )
            .unwrap();
        let (lock, wait) = &*seen;
        let mut text = lock.lock().unwrap();
        while !text.contains(&marker) {
            let (t, timeout) = wait.wait_timeout(text, Duration::from_secs(5)).unwrap();
            text = t;
            assert!(!timeout.timed_out(), "no echo of {marker}");
        }
        text.clear();
        drop(text);
        took.push(at.elapsed().as_secs_f64() * 1000.0);
        if i % 20 == 19 {
            // Ctrl-U: keep cat's line short.
            client.request(input("\x15", None), T).unwrap();
        }
    }
    took.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let (p50, p95, max) = (took[49], took[94], took[99]);
    println!("LATENCY key→echo over {argv:?}: p50 {p50:.1} ms, p95 {p95:.1} ms, max {max:.1} ms");
    if let Ok(limit) = std::env::var("MOORING_LATENCY_P95_MS") {
        assert!(p95 <= limit.parse::<f64>().unwrap(), "p95 {p95:.1} ms");
    }
}

/// Step 3: a `watch` that takes the terminal over sizes it with `resize`, and the
/// program sees the new size; a stream that only looks may not.
#[test]
fn a_taken_terminal_follows_the_remote_panes_size() {
    let m = Machine::start(
        "trap 'stty size' WINCH; stty size; while kill -0 $PPID 2>/dev/null; do sleep 0.05; done",
    );
    let c = connect(&m.remote());
    let seen = Arc::new((Mutex::new(String::new()), Condvar::new()));
    let watch = |take: bool| {
        let seen = Arc::clone(&seen);
        let on = move |body: StreamBody| {
            let b64 = base64::engine::general_purpose::STANDARD;
            if let StreamBody::Output { vt } | StreamBody::Screen { vt, .. } = body {
                let bytes = b64.decode(vt).unwrap_or_default();
                seen.0
                    .lock()
                    .unwrap()
                    .push_str(&String::from_utf8_lossy(&bytes));
                seen.1.notify_all();
            }
        };
        let op = Op::Watch {
            terminal: "far".into(),
            take,
        };
        c.stream(op, on, T).unwrap().0
    };
    let looking = watch(false);
    let refused = c.request(
        Op::Resize {
            stream: looking,
            cols: 132,
            rows: 40,
        },
        T,
    );
    assert!(refused.unwrap_err().to_string().contains("没有接管"));
    let taken = watch(true);
    c.request(
        Op::Resize {
            stream: taken,
            cols: 132,
            rows: 40,
        },
        T,
    )
    .unwrap();
    let (lock, wait) = &*seen;
    let mut text = lock.lock().unwrap();
    while !text.contains("40 132") {
        let (t, timeout) = wait.wait_timeout(text, Duration::from_secs(5)).unwrap();
        text = t;
        assert!(
            !timeout.timed_out(),
            "the program never saw 40x132: {:?}",
            *text
        );
    }
}

/// Step 4: another desktop opens a terminal there (once per request), settles a
/// conversation with the turn it saw, and ends the terminal.
#[test]
fn another_desktop_opens_settles_and_ends() {
    let m = Machine::start("exec sleep 30");
    let socket = m.root.join("workbench.sock");
    let workspace = || match rpc(&socket, &Request::Workspace).unwrap() {
        Reply::Workspace(w) => w,
        other => panic!("{other:?}"),
    };
    let c = connect(&m.remote());
    let open = || Op::Open {
        cwd: Some("/tmp".into()),
        space: None,
        agent: None,
        prompt: None,
        task: None,
        images: vec![],
        resume: None,
        worktree: false,
        request: Some("o1".into()),
    };
    let first = c.request(open(), T).unwrap();
    let again = c.request(open(), T).unwrap();
    assert_eq!(first, again, "the same request opens one terminal");
    let terminal = first["terminal"].as_str().unwrap().to_owned();
    let w = workspace();
    assert_eq!(w.terminals.len(), 2);
    assert!(w.terminal_tab(&terminal).is_some());

    // A Codex conversation in `far`'s place, to settle.
    let codex = m.root.join("codex");
    std::os::unix::fs::symlink("/bin/sh", &codex).unwrap();
    let log = m.root.join("log.jsonl");
    let meta = json!({"type": "session_meta", "payload": {"id": "far-codex", "cwd": "/tmp"}});
    let started = json!({
        "type": "event_msg", "timestamp": "2026-12-02T12:00:00Z",
        "payload": {"type": "task_started", "turn_id": "unchanged-turn"},
    });
    std::fs::write(&log, format!("{meta}\n{started}\n")).unwrap();
    let pid_file = m.root.join("pid");
    let launch = Request::Launch {
        id: "agent".into(),
        space: "s".into(),
        argv: vec![
            codex.to_string_lossy().into_owned(),
            "-c".into(),
            format!("echo $$ > '{}'; sleep 30", pid_file.display()),
        ],
        cwd: "/tmp".into(),
        cols: 80,
        rows: 24,
        scheme: Default::default(),
        colors: None,
        start: None,
    };
    rpc(&socket, &launch).unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    let pid = loop {
        if let Ok(Ok(p)) = std::fs::read_to_string(&pid_file).map(|p| p.trim().parse::<u32>()) {
            break p;
        }
        assert!(Instant::now() < until, "no pid");
        std::thread::sleep(Duration::from_millis(20));
    };
    let hook = Request::Hook {
        runtime: Agent::Codex,
        pid,
        cli_session_id: "far-codex".into(),
        transcript: log.to_string_lossy().into_owned(),
        ended: false,
        event: None,
        facts: Default::default(),
        terminal: None,
        token: None,
        cwd: String::new(),
    };
    rpc(&socket, &hook).unwrap();
    let session = workspace().agent_sessions[0].id.clone();
    let card = || -> Value {
        let list = c.request(Op::List, T).unwrap();
        list["terminals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|card| card["session"] == session)
            .unwrap()
            .clone()
    };
    let until = Instant::now() + Duration::from_secs(10);
    let first = loop {
        let snapshot = card();
        if snapshot["turn"].as_str().is_some() {
            break snapshot;
        }
        assert!(
            Instant::now() < until,
            "the conversation turn never appeared"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    let turn = first["turn"].as_str().unwrap();
    assert_eq!(first["outcome_seen"], "Open");
    let settle = |shown: &Value, outcome: Value, turn: &str, request: &str| Op::Outcome {
        session: session.clone(),
        seen: shown["outcome_seen"].clone(),
        outcome,
        turn: turn.to_owned(),
        version: shown["outcome_version"].as_str().unwrap().to_owned(),
        request: Some(request.into()),
    };
    let desktop = |outcome| {
        rpc(
            &socket,
            &Request::Edit {
                request: None,
                edit: Edit::SetOutcome {
                    id: session.clone(),
                    outcome,
                    seen: None,
                },
            },
        )
        .unwrap();
    };
    let outcome = || workspace().agent_sessions[0].outcome.clone();
    let completed = json!("Completed");
    let open = json!("Open");

    let refused = c.request(
        settle(&first, completed.clone(), "older-turn", "wrong-turn"),
        T,
    );
    assert!(refused.unwrap_err().to_string().contains("新的一轮"));
    desktop(Outcome::Abandoned);
    let refused = c.request(settle(&first, completed.clone(), turn, "stale"), T);
    assert!(refused.unwrap_err().to_string().contains("结局已变"));
    assert_eq!(outcome(), Outcome::Abandoned);
    desktop(Outcome::Completed);
    assert!(
        c.request(settle(&first, completed.clone(), turn, "same-target"), T)
            .is_err(),
        "a stale click does not get ownership of a desktop decision"
    );
    desktop(Outcome::Open);
    let reopened = card();
    let done = || settle(&reopened, completed.clone(), turn, "done");
    let receipt = c.request(done(), T).unwrap();
    let closed = json!({ "outcome_seen": completed, "outcome_version": receipt["version"] });
    assert!(receipt["version"].is_string());
    assert_eq!(outcome(), Outcome::Completed);
    desktop(Outcome::Open);
    desktop(Outcome::Completed);
    assert_eq!(
        c.request(done(), T).unwrap(),
        receipt,
        "the retry returns its own original receipt"
    );
    let current = card();
    assert_eq!(current["turn"], turn, "the ABA stays within one turn");
    assert_ne!(current["outcome_version"], receipt["version"]);
    assert!(c
        .request(settle(&closed, open.clone(), turn, "undo-old-done"), T)
        .is_err());
    assert_eq!(
        outcome(),
        Outcome::Completed,
        "the newer desktop decision remains"
    );
    assert!(c
        .request(settle(&current, completed.clone(), turn, "same-value"), T)
        .unwrap()["version"]
        .is_null());
    desktop(Outcome::Open);

    let ask = card();
    let snooze = || settle(&ask, json!("DeferOneHour"), turn, "relative-snooze");
    let before = fibo_core::time::now();
    let relative = c.request(snooze(), T).unwrap();
    let Outcome::Deferred { until, .. } = outcome() else {
        panic!("relative snooze must apply on the host");
    };
    assert!((before + 3600..=fibo_core::time::now() + 3600).contains(&until));
    assert_eq!(relative["current"], json!(outcome()));
    // A relative reminder is a different instruction from explicitly writing
    // that exact resulting time. Retrying the relative one keeps the old time.
    let explicit = settle(&ask, json!(outcome()), turn, "relative-snooze");
    assert!(c.request(explicit, T).is_err());
    assert_eq!(c.request(snooze(), T).unwrap(), relative);
    desktop(Outcome::Open);
    let replay = c.request(snooze(), T).unwrap();
    assert_eq!(replay["version"], relative["version"]);
    assert_eq!(replay["current"], Value::Null, "no stale undo button");

    let first_reminder = Outcome::Deferred {
        reason: "first reminder".into(),
        until: fibo_core::time::now() + 3600,
    };
    let second_reminder = Outcome::Deferred {
        reason: "later reminder".into(),
        until: fibo_core::time::now() + 7200,
    };
    c.request(settle(&card(), json!(first_reminder), turn, "snooze"), T)
        .unwrap();
    let snoozed = card();
    assert_eq!(snoozed["outcome_seen"], json!(first_reminder));
    let receipt = c
        .request(
            settle(&snoozed, completed.clone(), turn, "settle-snoozed"),
            T,
        )
        .unwrap();
    let closed = json!({ "outcome_seen": completed, "outcome_version": receipt["version"] });
    assert!(c
        .request(
            settle(&closed, open.clone(), "older-turn", "stale-reopen"),
            T
        )
        .is_err());
    c.request(
        settle(&closed, snoozed["outcome_seen"].clone(), turn, "undo-done"),
        T,
    )
    .unwrap();
    assert_eq!(
        outcome(),
        first_reminder,
        "undo keeps the original reason and deadline"
    );
    let old_reminder = card();
    desktop(second_reminder.clone());
    let refused = c.request(settle(&old_reminder, open, turn, "stale-reminder"), T);
    assert!(refused.unwrap_err().to_string().contains("结局已变"));
    assert_eq!(
        outcome(),
        second_reminder,
        "a different reminder is a different outcome"
    );

    let end = || Op::End {
        terminal: terminal.clone(),
        request: Some("e1".into()),
    };
    c.request(end(), T).unwrap();
    c.request(end(), T).unwrap();
    assert!(workspace().terminal_tab(&terminal).is_none());
}
