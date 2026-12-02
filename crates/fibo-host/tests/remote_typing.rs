//! Another desktop typing into this machine's terminal over `fibo remote` (multi-machine
//! step 2, docs/multi-machine/spec.md): raw input lands once, and its echo comes back fast.
#[path = "support/tied.rs"]
mod tied;
use base64::Engine;
use fibo_core::{model::*, protocol::*};
use fibo_remote::client::Client;
use fibo_remote::protocol::{Hello, Op, StreamBody};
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
    connect_as(argv, "desk-1")
}

fn connect_as(argv: &[String], device: &str) -> Client {
    let c = Client::spawn(argv).unwrap();
    let hello = Op::Hello {
        version: Some(fibo_remote::protocol::VERSION),
        client: Some(device.into()),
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
    let again = connect(&m.remote());
    again.request(input("one\r", Some("k1")), T).unwrap();
    // Arrows and control keys go as the emulator encoded them.
    again.request(input("two\x1b[D\r", Some("k2")), T).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let text = std::fs::read_to_string(&typed).unwrap();
    let _ = std::fs::remove_file(&typed);
    assert_eq!(text.matches("one").count(), 1, "{text:?}");
    assert!(text.contains("two\x1b[D"), "{text:?}");
    let empty = again.request(input("", None), T).unwrap_err();
    assert!(empty.to_string().contains("1 字节"), "{empty}");
}

#[test]
fn reconnect_reads_the_original_receipt_without_typing_again() {
    use std::io::{BufRead, BufReader, Write};

    let typed =
        std::env::temp_dir().join(format!("fibo-receipt-{}", uuid::Uuid::new_v4().simple()));
    let m = Machine::start(&format!("stty -echo; exec cat >> '{}'", typed.display()));
    let argv = m.remote();
    let socket = m.root.join("workbench.sock");
    let Reply::Workspace(w) = rpc(&socket, &Request::Workspace).unwrap() else {
        panic!("workspace");
    };
    let term = w.terminals.iter().find(|t| t.id == "far").unwrap();
    let log = m.root.join("outbox.jsonl");
    std::fs::write(
        &log,
        concat!(
            r#"{"type":"session_meta","payload":{"id":"outbox-session","cwd":"/tmp"}}"#,
            "\n"
        ),
    )
    .unwrap();
    rpc(
        &socket,
        &Request::Hook {
            runtime: Agent::Codex,
            pid: term.pid.expect("running terminal"),
            cli_session_id: "outbox-session".into(),
            transcript: log.to_string_lossy().into_owned(),
            ended: false,
            event: None,
            facts: Default::default(),
            terminal: Some("far".into()),
            cwd: "/tmp".into(),
        },
    )
    .unwrap();
    let Reply::Workspace(w) = rpc(&socket, &Request::Workspace).unwrap() else {
        panic!("workspace");
    };
    let session = w
        .current_agent("far")
        .expect("outbox session is bound")
        .id
        .clone();
    let check = |id: &str| Op::Receipt { request: id.into() };
    let mut first = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn_tied()
        .unwrap();
    let mut input = first.stdin.take().unwrap();
    let mut output = BufReader::new(first.stdout.take().unwrap());
    let hi = serde_json::json!({"id": 1, "op": "hello", "version": fibo_remote::protocol::VERSION, "client": "outbox-test"});
    writeln!(input, "{hi}").unwrap();
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    assert!(line.contains("receipt"), "{line}");
    // Lose the response side before the original send is written.
    drop(output);
    let send = serde_json::json!({
        "id": 2, "op": "send", "terminal": "far", "session": session, "text": "one-only",
        "enter": true, "request": "lost-reply",
    });
    writeln!(input, "{send}").unwrap();
    drop(input);
    let status = first.wait().unwrap();
    assert!(status.success(), "{status}");

    let client = connect_as(&argv, "outbox-test");
    for _ in 0..2 {
        assert_eq!(
            client.request(check("lost-reply"), T).unwrap(),
            serde_json::json!({"state":"applied"})
        );
    }
    assert_eq!(
        client.request(check("expired-or-absent"), T).unwrap(),
        serde_json::json!({"state":"missing"})
    );
    let other = connect_as(&argv, "other-device");
    assert_eq!(
        other.request(check("lost-reply"), T).unwrap(),
        serde_json::json!({"state":"missing"})
    );

    let rejected = Op::Send {
        session: Some(String::new()),
        terminal: "not-a-terminal".into(),
        text: "must-not-appear".into(),
        enter: true,
        request: Some("rejected".into()),
        images: vec![],
    };
    assert!(client.request(rejected, T).is_err());
    let receipt = client.request(check("rejected"), T).unwrap();
    assert_eq!(receipt["state"], "refused");
    assert!(!receipt["error"].as_str().unwrap().is_empty());
    let text = std::fs::read_to_string(&typed).unwrap();
    let _ = std::fs::remove_file(&typed);
    assert_eq!(text.lines().collect::<Vec<_>>(), ["one-only"], "{text:?}");
}

#[test]
fn failure_after_the_terminal_read_text_keeps_the_receipt_uncertain() {
    let typed =
        std::env::temp_dir().join(format!("fibo-partial-{}", uuid::Uuid::new_v4().simple()));
    let m = Machine::start(&format!(
        "stty -echo -icanon min 1 time 0; dd bs=1 count=8 of='{}' 2>/dev/null",
        typed.display()
    ));
    let client = connect(&m.remote());
    let send = || Op::Send {
        session: None,
        terminal: "far".into(),
        text: "onlyonce".into(),
        enter: true,
        request: Some("partial-text".into()),
        images: vec![],
    };
    assert!(
        client.request(send(), T).is_err(),
        "terminal exited before Enter"
    );
    let receipt = client
        .request(
            Op::Receipt {
                request: "partial-text".into(),
            },
            T,
        )
        .unwrap();
    assert_eq!(receipt, serde_json::json!({"state":"uncertain"}));
    assert!(client.request(send(), T).is_err());
    let text = std::fs::read_to_string(&typed).unwrap();
    let _ = std::fs::remove_file(&typed);
    assert_eq!(text, "onlyonce");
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
        resume: None,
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
    std::fs::write(
        &log,
        "{\"type\":\"session_meta\",\"payload\":{\"id\":\"far-codex\",\"cwd\":\"/tmp\"}}\n",
    )
    .unwrap();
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
        cwd: String::new(),
    };
    rpc(&socket, &hook).unwrap();
    let session = workspace().agent_sessions[0].id.clone();
    let settle = |outcome: &str, turn: Option<&str>, request: &str| Op::Outcome {
        session: session.clone(),
        outcome: outcome.into(),
        turn: turn.map(str::to_owned),
        request: Some(request.into()),
    };
    let refused = c.request(settle("done", Some("an older turn"), "s1"), T);
    assert!(refused.unwrap_err().to_string().contains("新的一轮"));
    c.request(settle("done", None, "s2"), T).unwrap();
    let outcome = |w: Workspace| w.agent_sessions[0].outcome.clone();
    assert_eq!(outcome(workspace()), Outcome::Completed);
    // Resent after the user reopened it here: the first answer, not a second done.
    rpc(
        &socket,
        &Request::Edit {
            request: None,
            edit: Edit::SetOutcome {
                id: session.clone(),
                outcome: Outcome::Open,
                seen: None,
            },
        },
    )
    .unwrap();
    c.request(settle("done", None, "s2"), T).unwrap();
    assert_eq!(outcome(workspace()), Outcome::Open);
    // Put off from a phone: comes back by itself, an hour on.
    c.request(settle("deferred", None, "s3"), T).unwrap();
    let Outcome::Deferred { until, .. } = outcome(workspace()) else {
        panic!("not deferred");
    };
    let left = until.saturating_sub(fibo_core::time::now());
    assert!((3500..=3600).contains(&left), "{left}");

    let end = || Op::End {
        terminal: terminal.clone(),
        request: Some("e1".into()),
    };
    c.request(end(), T).unwrap();
    c.request(end(), T).unwrap();
    assert!(workspace().terminal_tab(&terminal).is_none());
}
