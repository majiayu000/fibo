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
use std::io::Write;
use std::time::{Duration, Instant};

fn open(h: &Host, kind: &str, typed: &str) {
    let script = h.root.join("input_box.py");
    fs::write(&script, include_str!("fixtures/input_box.py")).unwrap();
    let body = format!(
        "python3 {} {kind} {}",
        shell_quote(&script.to_string_lossy()),
        shell_quote(typed)
    );
    if matches!(kind, "codex" | "codex-plain") {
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

fn draft_instance(reply: &Value) -> &str {
    reply["draft_instance"]
        .as_str()
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| panic!("no draft instance: {reply}"))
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
        // A previous phone's blind join must not submit an unseen draft.
        let why = phone.error(message(json!({"draft":"join"})));
        assert!(why.contains("消息未发送，请重新查看草稿"), "{why}");
        let held = phone.ok(message(json!({})));
        let join = message(json!({"draft_instance":draft_instance(&held)}));
        assert_eq!(phone.ok(join.clone()), json!({}));
        phone.ok(join);
        assert_eq!(got(&h, kind), format!("{}\r", pasted("hi")), "{kind}");
    }
}

#[test]
fn a_numbered_draft_survives_a_reconnect_and_joins_a_picture_only_once() {
    let h = Host::start();
    open(&h, "codex", "1. first draft");
    let mut phone = Remote::open(&h, None, &[]);
    let image = phone.ok(json!({"op":"image","data":"iVBORw0KGgo="}))["path"].clone();
    let ask = json!({"op":"send","terminal":"codex","text":" from phone","images":[image],
        "enter":true,"draft":"ask","request":"one-picture"});
    let held = phone.ok(ask.clone());
    assert_eq!(held["draft"], "1. first draft");
    let mut join = ask.clone();
    join["draft_instance"] = draft_instance(&held).into();
    drop(phone);
    let mut phone = Remote::open(&h, None, &[]);
    assert_eq!(phone.ok(ask.clone()), held);
    assert_eq!(got(&h, "codex"), "");
    assert_eq!(phone.ok(join.clone()), json!({}));
    drop(phone);
    let mut phone = Remote::open(&h, None, &[]);
    assert_eq!(phone.ok(join), json!({}));
    assert_eq!(phone.ok(ask), json!({}));
    h.wait_screen("codex", "1. first draft[Image #1] from phone");
    assert_eq!(
        got(&h, "codex"),
        format!(
            "{}{}\r",
            pasted(image.as_str().unwrap()),
            pasted(" from phone")
        )
    );
}

#[test]
fn blank_lines_inside_a_draft_are_not_the_footer() {
    for kind in ["codex-plain", "codex", "claude"] {
        let h = Host::start();
        open(&h, kind, "\n\nfirst paragraph\n\nsecond paragraph");
        let mut phone = Remote::open(&h, None, &[]);
        let held = phone.ok(json!({"op":"send","terminal":kind,"text":"hi",
            "enter":true,"draft":"ask","request":"paragraphs"}));
        assert_eq!(
            got(&h, kind),
            "",
            "{kind}: no paste or Enter may reach the PTY"
        );
        assert_eq!(
            held["draft"], "first paragraph\n\nsecond paragraph",
            "{kind}"
        );
    }
}

#[test]
fn an_edit_past_the_preview_holds_text_queue_and_pictures_until_seen() {
    let h = Host::start();
    let mut phone = Remote::open(&h, None, &[]);
    let original = format!("{0}\n{0}\n{0}", "x".repeat(75));
    for kind in ["claude", "codex"] {
        open(&h, kind, &original);
        let image = phone.ok(json!({"op":"image","data":"iVBORw0KGgo="}))["path"].clone();
        let session = h.workspace().current_agent(kind).unwrap().id.clone();
        let mut ask = json!({"op":"send","terminal":kind,"session":session,"text":"suffix",
            "enter":true,"draft":"ask","request":format!("{kind}-edit")});
        let first = phone.ok(ask.clone());
        ask["draft_instance"] = draft_instance(&first).into();
        h.call(Request::SendText {
            id: kind.into(),
            session: Some(session),
            text: "EDIT".into(),
            submit: false,
        })
        .unwrap();
        h.wait_screen(kind, "EDIT");
        let changed = phone.ok(ask.clone());
        assert_eq!(
            changed["draft"], first["draft"],
            "the preview did not change"
        );
        assert_ne!(draft_instance(&changed), draft_instance(&first));
        for extra in [
            json!({"how":"queue"}),
            json!({"how":"steer"}),
            json!({"images":[image]}),
        ] {
            let mut stale = ask.clone();
            stale
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            assert_eq!(phone.ok(stale), changed);
        }
        assert_eq!(got(&h, kind), pasted("EDIT"));
        ask["draft_instance"] = draft_instance(&changed).into();
        assert_eq!(phone.ok(ask.clone()), json!({}));
        assert_eq!(phone.ok(ask), json!({}));
        assert_eq!(
            got(&h, kind),
            format!("{}{}\r", pasted("EDIT"), pasted("suffix"))
        );
    }
}

#[test]
fn a_join_cannot_target_a_missing_or_retyped_draft() {
    let h = Host::start();
    open(&h, "claude", "same words");
    let mut phone = Remote::open(&h, None, &[]);
    let ask = json!({"op":"send","terminal":"claude","text":"suffix","enter":true,
        "draft":"ask","request":"gone"});
    let first = phone.ok(ask.clone());
    let mut join = ask.clone();
    join["draft_instance"] = draft_instance(&first).into();
    h.call(Request::SendKeys {
        id: "claude".into(),
        keys: vec!["enter".into()],
    })
    .unwrap();
    h.wait_screen("claude", "❯ same words\n\n⏺ READY");
    let why = phone.error(join.clone());
    assert!(why.contains("消息未发送，请重新查看草稿"), "{why}");
    assert_eq!(got(&h, "claude"), "\r");
    h.call(Request::SendText {
        id: "claude".into(),
        session: None,
        text: "same words".into(),
        submit: false,
    })
    .unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while h.screen("claude").matches("❯ same words").count() != 2 {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    let again = phone.ok(join);
    assert_eq!(again["draft"], "same words");
    assert_ne!(draft_instance(&again), draft_instance(&first));
    assert_eq!(got(&h, "claude"), format!("\r{}", pasted("same words")));
}

#[test]
fn send_now_must_not_submit_a_draft_alongside_the_queue() {
    let h = Host::start();
    open(&h, "claude", "still typing");
    let mut phone = Remote::open(&h, None, &[]);
    let now = phone.scoped(json!({"op":"sendnow","terminal":"claude","request":"queue-now"}));
    let why = phone.error(now);
    assert!(why.contains("输入框"), "{why}");
    assert_eq!(got(&h, "claude"), "");
}

#[test]
fn an_empty_box_and_a_phone_that_never_asks_send_as_before() {
    let h = Host::start();
    let mut phone = Remote::open(&h, None, &[]);
    for kind in ["claude", "codex", "codex-plain"] {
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

/// 总管 is somebody's to talk to: a report that came while they were typing would go out joined
/// to their words. It waits, and goes in once the box is empty, with nothing else to wake it.
#[test]
fn a_report_waits_for_the_words_its_starter_is_being_typed() {
    let h = Host::start();
    let script = h.root.join("input_box.py");
    fs::write(&script, include_str!("fixtures/input_box.py")).unwrap();
    let box_with = |typed: &str| {
        format!(
            "python3 {} claude {}",
            shell_quote(&script.to_string_lossy()),
            shell_quote(typed)
        )
    };
    let row = |id: &str, text: &str, done: bool| {
        let message = match done {
            false => json!({"content":text}),
            true => json!({"id":"m","role":"assistant","stop_reason":"end_turn",
                "content":[{"type":"text","text":text}]}),
        };
        json!({"type":if done {"assistant"} else {"user"},"uuid":format!("{id}-{done}"),
            "cwd":h.root,"entrypoint":"cli","userType":"external","message":message})
    };
    let talked = [row("p", "派个活", false), row("p", "派出去了", true)];
    h.claude("parent", &h.root, &talked, &box_with("再加一"));
    h.wait_screen("parent", "READY");
    let log = h.claude("child", &h.root, &[row("c", "审一下", false)], "cat");
    let parent_session = h.workspace().current_agent("parent").unwrap().id.clone();
    h.call(Request::ReportToSession {
        child: "child".into(),
        parent: "parent".into(),
        parent_session,
    })
    .unwrap();
    let mut answer = row("c", "审完了，没发现问题", true);
    answer["sessionId"] = json!(log.file_stem().unwrap().to_str().unwrap());
    answer["timestamp"] = json!(fibo_core::content::now());
    let mut file = fs::OpenOptions::new().append(true).open(&log).unwrap();
    writeln!(file, "{answer}").unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    while !h
        .workspace()
        .content
        .values()
        .any(|c| c.last_reply.contains("审完了"))
    {
        assert!(Instant::now() < until, "the child's answer was never read");
        std::thread::sleep(Duration::from_millis(50));
    }
    // Longer than it takes to look again.
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(got(&h, "claude"), "", "nothing joins a half-typed sentence");
    // They send it: the box is empty.
    h.call(Request::SendKeys {
        id: "parent".into(),
        keys: vec!["enter".into()],
    })
    .unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    while !got(&h, "claude").ends_with("\x1b[201~\r") {
        assert!(Instant::now() < until, "{:?}", got(&h, "claude"));
    }
    let typed = got(&h, "claude");
    assert!(typed.starts_with("\r\x1b[200~<fibo from="), "{typed:?}");
    assert_eq!(typed.matches("审完了，没发现问题").count(), 1, "{typed:?}");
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
