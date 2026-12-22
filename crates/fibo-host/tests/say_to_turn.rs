//! `AgentControl::Say` on a real PTY: a button's message reaches only the conversation and
//! turn it was written for, once, with the key that fits what the Agent is doing.
#[path = "remote_v2/common.rs"]
mod common;
use common::*;
use fibo_core::{model::shell_quote, protocol::*, status};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const TEXT: &str = "PR checks failed:\n- CI / test";
const PASTED: &str = "\x1b[200~PR checks failed:\n- CI / test\x1b[201~";

/// Raw mode with bracketed paste, as the CLIs run; every byte it gets is kept.
fn prompt(h: &Host, name: &str, screen: &str) -> (String, PathBuf) {
    let captured = h.root.join(format!("{name}-input"));
    let script = h.root.join(format!("{name}.py"));
    let json = |s: &str| serde_json::to_string(s).unwrap();
    fs::write(
        &script,
        format!(
            "import os,tty\ntty.setraw(0)\nf=open({},'wb',buffering=0)\nprint('\\x1b[?2004h'+{}+'READY',flush=True)\nwhile True: f.write(os.read(0,4096))\n",
            json(&captured.to_string_lossy()),
            json(&screen.replace('\n', "\r\n")),
        ),
    )
    .unwrap();
    let run = format!("python3 {}", shell_quote(&script.to_string_lossy()));
    (run, captured)
}

fn codex_event(kind: &str, turn: &str) -> serde_json::Value {
    json!({"type":"event_msg","timestamp":"2026-12-22T12:00:00Z","payload":{"type":kind,"turn_id":turn}})
}

fn wait_turn(h: &Host, id: &str, turn: &str, phase: status::Phase) -> ControlTarget {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let w = h.workspace();
        let s = w.current_agent(id).unwrap();
        let now = status::of(&w, s, fibo_core::content::now()).phase();
        if w.current_turn(&s.id) == Some(turn) && now == phase {
            return ControlTarget {
                session: s.id.clone(),
                turn: turn.into(),
            };
        }
        assert!(
            Instant::now() < until,
            "{id}: {:?} {now:?}",
            w.current_turn(&s.id)
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn say(id: &str, target: &ControlTarget, request: &RequestId) -> Request {
    say_if(id, target, request, None)
}

fn say_if(
    id: &str,
    target: &ControlTarget,
    request: &RequestId,
    idle_input: Option<u64>,
) -> Request {
    Request::Once {
        request: request.clone(),
        inner: Box::new(Request::ControlAgent {
            id: id.into(),
            target: target.clone(),
            action: AgentControl::Say {
                text: TEXT.into(),
                idle_input,
            },
        }),
    }
}

fn append(log: &Path, row: serde_json::Value) {
    use std::io::Write;
    let mut file = fs::OpenOptions::new().append(true).open(log).unwrap();
    writeln!(file, "{row}").unwrap();
}

#[test]
fn a_message_reaches_only_the_turn_it_was_written_for_and_only_once() {
    let h = Host::start();
    let (run, captured) = prompt(&h, "idle", "");
    let log = h.codex(
        "idle",
        &h.root,
        &[
            codex_event("task_started", "one"),
            codex_event("task_complete", "one"),
        ],
        &run,
    );
    h.wait_screen("idle", "READY");
    let seen = wait_turn(&h, "idle", "one", status::Phase::Idle);

    // Another conversation, or a turn that is not the current one, gets nothing.
    for wrong in [
        ControlTarget {
            session: "another".into(),
            ..seen.clone()
        },
        ControlTarget {
            turn: "zero".into(),
            ..seen.clone()
        },
    ] {
        assert!(h.call(say("idle", &wrong, &RequestId::fresh())).is_err());
    }
    assert_eq!(fs::read(&captured).unwrap(), b"");

    let request = RequestId::fresh();
    for _ in 0..2 {
        h.call(say("idle", &seen, &request)).unwrap();
    }
    std::thread::sleep(Duration::from_millis(200));
    let sent = format!("{PASTED}\r");
    assert_eq!(fs::read(&captured).unwrap(), sent.as_bytes());

    // The next turn began after the preview was opened: the old text stays out of it.
    append(&log, codex_event("task_started", "two"));
    let now = wait_turn(&h, "idle", "two", status::Phase::Working);
    assert!(h.call(say("idle", &seen, &RequestId::fresh())).is_err());
    assert_eq!(fs::read(&captured).unwrap(), sent.as_bytes());

    // Working: Codex queues with Tab, where Enter would steer the step at hand.
    h.call(say("idle", &now, &RequestId::fresh())).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        fs::read(&captured).unwrap(),
        format!("{sent}{PASTED}\t").as_bytes()
    );
}

#[test]
fn an_open_approval_takes_no_message() {
    let h = Host::start();
    let menu = include_str!("fixtures/screens/codex/approval-cargo-test.txt");
    let (run, captured) = prompt(&h, "asks", menu);
    h.codex("asks", &h.root, &[codex_event("task_started", "one")], &run);
    h.wait_screen("asks", "Yes");
    let w = h.workspace();
    let session = w.current_agent("asks").unwrap().id.clone();
    let target = ControlTarget {
        turn: w.current_turn(&session).unwrap_or_default().into(),
        session,
    };
    let error = h
        .call(say("asks", &target, &RequestId::fresh()))
        .unwrap_err()
        .to_string();
    assert!(
        ["审批", "approval", "回答", "answer"]
            .iter()
            .any(|w| error.contains(w)),
        "{error}"
    );
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(fs::read(&captured).unwrap(), b"");
}

/// Shows `screen` and takes no paste until `go` exists, then clears it and takes one.
fn opens_later(h: &Host, name: &str, screen: &str) -> (String, PathBuf, PathBuf) {
    let (captured, go) = (
        h.root.join(format!("{name}-input")),
        h.root.join(format!("{name}-go")),
    );
    let script = h.root.join(format!("{name}.py"));
    let json = |s: &str| serde_json::to_string(s).unwrap();
    fs::write(
        &script,
        format!(
            "import os,time,tty\ntty.setraw(0)\nf=open({},'wb',buffering=0)\nprint({}+'READY',flush=True)\nwhile not os.path.exists({}): time.sleep(.02)\nprint('\\x1b[2J\\x1b[H\\x1b[?2004hPASTE',flush=True)\nwhile True: f.write(os.read(0,4096))\n",
            json(&captured.to_string_lossy()),
            json(&screen.replace('\n', "\r\n")),
            json(&go.to_string_lossy()),
        ),
    )
    .unwrap();
    let run = format!("python3 {}", shell_quote(&script.to_string_lossy()));
    (run, captured, go)
}

/// Refused before the first byte, the same request is sent for real once it can be; after
/// that its id has its answer and types nothing more.
fn refused_then_sent(h: &Host, name: &str, request: Request, go: &Path, captured: &Path) {
    h.call(request.clone()).unwrap_err();
    assert_eq!(fs::read(captured).unwrap(), b"");
    fs::write(go, "").unwrap();
    h.wait_screen(name, "PASTE");
    let until = Instant::now() + Duration::from_secs(20);
    // The menu's facts leave a moment after its screen does.
    while let Err(why) = h.call(request.clone()) {
        assert!(Instant::now() < until, "{name}: still refused: {why}");
        assert_eq!(fs::read(captured).unwrap(), b"");
        std::thread::sleep(Duration::from_millis(100));
    }
    h.call(request).unwrap();
    std::thread::sleep(Duration::from_millis(400));
}

#[test]
fn a_message_refused_before_typing_is_typed_when_sent_again() {
    let h = Host::start();
    let done = [
        codex_event("task_started", "one"),
        codex_event("task_complete", "one"),
    ];
    for (name, reply) in [("button", false), ("reply", true)] {
        let (run, captured, go) = opens_later(&h, name, "");
        h.codex(name, &h.root, &done, &run);
        h.wait_screen(name, "READY");
        let seen = wait_turn(&h, name, "one", status::Phase::Idle);
        let idle = reply.then(|| h.workspace().review_input(&seen.session).unwrap());
        let request = say_if(name, &seen, &RequestId::fresh(), idle);
        refused_then_sent(&h, name, request, &go, &captured);
        assert_eq!(
            fs::read(&captured).unwrap(),
            format!("{PASTED}\r").as_bytes(),
            "{name}"
        );
    }
}

#[test]
fn a_message_an_approval_held_back_is_typed_once_it_is_gone() {
    let h = Host::start();
    let menu = include_str!("fixtures/screens/codex/approval-cargo-test.txt");
    let (run, captured, go) = opens_later(&h, "held", menu);
    h.codex("held", &h.root, &[codex_event("task_started", "one")], &run);
    h.wait_screen("held", "Yes");
    let w = h.workspace();
    let session = w.current_agent("held").unwrap().id.clone();
    let target = ControlTarget {
        turn: w.current_turn(&session).unwrap_or_default().into(),
        session,
    };
    let request = say("held", &target, &RequestId::fresh());
    refused_then_sent(&h, "held", request, &go, &captured);
    assert_eq!(
        fs::read(&captured).unwrap(),
        format!("{PASTED}\t").as_bytes()
    );
}
