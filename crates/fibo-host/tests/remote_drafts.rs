//! Words somebody left in the Agent's input box, and the row of a question that takes the
//! user's own answer: what reaches the PTY from a phone, and what does not.
#[path = "remote_v2/common.rs"]
mod common;
use common::*;
use fibo_core::{
    agent::Agent,
    model::shell_quote,
    protocol::{HookFacts, Request},
};
use serde_json::{json, Value};
use std::fs;
use std::time::{Duration, Instant};

fn open(h: &Host, kind: &str, typed: &str) {
    let script = h.root.join("input_box.py");
    fs::write(&script, include_str!("fixtures/input_box.py")).unwrap();
    let body = format!(
        "python3 {} {kind} {}",
        shell_quote(&script.to_string_lossy()),
        shell_quote(typed)
    );
    if kind == "codex" {
        let start = json!({"type":"event_msg","timestamp":"2026-12-24T01:00:00Z","payload":{"type":"task_started","turn_id":"t1"}});
        h.codex(kind, &h.root, &[start], &body);
    } else {
        let said = json!({"type":"user","uuid":"u","cwd":h.root,"entrypoint":"cli","userType":"external","message":{"content":"hello"}});
        h.claude(kind, &h.root, &[said], &body);
    }
    h.wait_screen(
        kind,
        if kind == "menu" {
            "esc to cancel"
        } else {
            "READY"
        },
    );
}

fn got(h: &Host, kind: &str) -> String {
    std::thread::sleep(Duration::from_millis(300));
    fs::read_to_string(h.root.join(format!("got-{kind}"))).unwrap()
}

fn pasted(text: &str) -> String {
    format!("\x1b[200~{text}\x1b[201~")
}

#[test]
fn a_message_waits_for_the_words_in_the_box_until_told_to_join_them() {
    let h = Host::start();
    let mut phone = Remote::open(&h, None, &[]);
    assert!(phone.ops().contains(&"senddraft".to_owned()));
    let secret = "ghp_0123456789abcdefghijklmnopqrstuvwxyz";
    for kind in ["claude", "codex"] {
        open(&h, kind, &format!("half a sentence {secret}"));
        let image = phone.ok(json!({"op":"image","data":"iVBORw0KGgo="}))["path"].clone();
        let message = |extra: Value| {
            let mut m = json!({"op":"send","terminal":kind,"text":"hi","enter":true,
                "draft":"ask","request":format!("{kind}-1")});
            let more = extra.as_object().unwrap().clone();
            m.as_object_mut().unwrap().extend(more);
            m
        };
        for extra in [
            json!({}),
            json!({"how":"queue"}),
            json!({"how":"steer"}),
            json!({"images":[image]}),
        ] {
            let held = phone.ok(message(extra.clone()));
            let words = held["draft"].as_str().unwrap();
            assert!(
                words.starts_with("half a sentence "),
                "{kind} {extra}: {held}"
            );
            assert!(!words.contains(secret), "{words}");
        }
        phone.error(message(json!({"draft":"clear"})));
        assert_eq!(got(&h, kind), "", "{kind}: nothing may be typed");
        // The very id that was held goes in once told to.
        assert_eq!(phone.ok(message(json!({"draft":"join"}))), json!({}));
        phone.ok(message(json!({"draft":"join"})));
        assert_eq!(got(&h, kind), format!("{}\r", pasted("hi")), "{kind}");
    }
}

#[test]
fn an_empty_box_and_a_phone_that_never_asks_send_as_before() {
    let h = Host::start();
    let mut phone = Remote::open(&h, None, &[]);
    for kind in ["claude", "codex"] {
        open(&h, kind, "");
        // An outbox sends its rows back to back; the box still shows the first one.
        for text in ["one", "two"] {
            let sent = phone.ok(json!({"op":"send","terminal":kind,"text":text,"enter":true,
                "draft":"ask","request":format!("{kind}-{text}")}));
            assert_eq!(sent, json!({}), "{kind} {text}");
        }
        let both = format!("{}\r{}\r", pasted("one"), pasted("two"));
        assert_eq!(got(&h, kind), both);
        // Someone types a few words, then an older phone sends: joined, as it always was.
        phone.ok(json!({"op":"send","terminal":kind,"text":"typed","enter":false}));
        phone.ok(json!({"op":"send","terminal":kind,"text":"old","enter":true}));
        let all = format!("{both}{}{}\r", pasted("typed"), pasted("old"));
        assert_eq!(got(&h, kind), all);
    }
}

fn question(phone: &mut Remote) -> Value {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let card = phone.ok(json!({"op":"list"}))["terminals"][0].clone();
        if card["own_answer"] == true && card["wait_instance"].is_string() {
            return card;
        }
        assert!(
            Instant::now() < until,
            "no question with its own row: {card}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn answer(card: &Value, text: &str, request: &str) -> Value {
    json!({"op":"keys","terminal":"menu","request":request,"keys":{
        "answer":text,"session":card["session"],"turn":card["turn"],"instance":card["wait_instance"]
    }})
}

#[test]
fn an_own_answer_goes_into_claudes_own_row_and_is_read_back_before_enter() {
    let h = Host::start();
    open(&h, "menu", "");
    let mut phone = Remote::open(&h, None, &[]);
    question(&mut phone);
    // The hook names the options' descriptions; the menu on screen keeps them.
    let w = h.workspace();
    let session = w.current_agent("menu").unwrap();
    let hook = Request::Hook {
        runtime: Agent::Claude,
        pid: w.terminals[0].pid.unwrap(),
        cli_session_id: session.cli_session_id.clone(),
        transcript: session.transcript.clone(),
        ended: false,
        event: Some("PermissionRequest".into()),
        facts: HookFacts {
            question: Some((
                "【Color】Which color should the button be?".into(),
                vec!["Red".into(), "Blue".into()],
            )),
            choice_notes: vec!["Loud and easy to spot".into(), "Calm".into()],
            ..Default::default()
        },
        terminal: None,
        token: None,
        cwd: String::new(),
    };
    h.call(hook).unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    let card = loop {
        let card = question(&mut phone);
        if card["choice_notes"] == json!(["Loud and easy to spot", "Calm"]) {
            break card;
        }
        assert!(Instant::now() < until, "no notes: {card}");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(card["wait_kind"], "choices");
    let mut stale = card.clone();
    stale["wait_instance"] = json!("an older question");
    phone.error(answer(&stale, "green", "stale"));
    assert_eq!(got(&h, "menu"), "");
    let words = "2. 绿色\nand a border";
    phone.ok(answer(&card, words, "own"));
    h.wait_screen("menu", "ANSWERED");
    phone.ok(answer(&card, words, "own"));
    phone.error(answer(&card, "again", "late"));
    let keys = format!("\x1b[B\x1b[B{}\r", pasted(words));
    assert_eq!(got(&h, "menu"), keys);
}

#[test]
fn an_own_answer_is_not_pasted_or_entered_on_any_doubt() {
    // The pointer does not move: no paste. The row shows other words: no Enter.
    for (doubt, reached) in [
        ("stuck", "\x1b[B".to_owned()),
        ("garble", format!("\x1b[B\x1b[B{}", pasted("green"))),
    ] {
        let h = Host::start();
        fs::write(h.root.join(doubt), "").unwrap();
        open(&h, "menu", "");
        let mut phone = Remote::open(&h, None, &[]);
        let card = question(&mut phone);
        phone.error(answer(&card, "green", "doubt"));
        assert_eq!(got(&h, "menu"), reached, "{doubt}");
        // With the pointer on that row a chat message would be the answer.
        if doubt == "garble" {
            phone.error(json!({"op":"send","terminal":"menu","text":"chat","enter":true}));
            assert_eq!(got(&h, "menu"), reached, "{doubt}");
        }
    }
}
