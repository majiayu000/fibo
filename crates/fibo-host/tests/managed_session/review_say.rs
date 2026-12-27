//! `AgentControl::Say`: words go only to the turn they were written for.
use super::review_complete::{append_turn, transcript, wait_for_turn, SESSION};
use super::*;
use fibo_core::status::Status;

const PANE: &str = "say";

/// Codex by name, a shell inside: every submitted line is kept in `said`; `menu` draws a
/// choice and waits on it.
fn fixture() -> Host {
    fixture_with_box(None)
}

fn fixture_with_box(initial: Option<&str>) -> Host {
    let h = Host::start();
    h.setup();
    let log = transcript(&h);
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    fs::write(
        &log,
        format!(
            "{}\n",
            serde_json::json!({
                "type": "session_meta",
                "payload": {"id":SESSION,"cwd":"/tmp","source":"cli","originator":"codex-tui"}
            })
        ),
    )
    .unwrap();
    append_turn(&h, "one", true);
    let codex = h.root.join("codex");
    std::os::unix::fs::symlink("/bin/sh", &codex).unwrap();
    let pid_file = h.root.join("say.pid");
    let body = match initial {
        Some(text) => format!(
            "cd {} && python3 -c {} codex {}; exit $?",
            shell_quote(&h.root.to_string_lossy()),
            shell_quote(include_str!("../fixtures/input_box.py")),
            shell_quote(text)
        ),
        None => format!(
            r#"while IFS= read -r line; do printf '%s\n' "$line" >> {}
            [ "$line" = menu ] && printf '\033[2J\033[HWhich target?\n> 1. staging\n  2. production\nEnter to select · Esc to cancel\n'
            done"#,
            shell_quote(&said_file(&h).to_string_lossy()),
        ),
    };
    let script = format!(
        "echo $$ > {}; {body}",
        shell_quote(&pid_file.to_string_lossy())
    );
    h.call(h.launch(
        PANE,
        &format!(
            "exec {} -c {}",
            shell_quote(&codex.to_string_lossy()),
            shell_quote(&script)
        ),
    ))
    .unwrap();
    let pid = wait_file(&pid_file).trim().parse().unwrap();
    h.call(Request::Hook {
        runtime: Agent::Codex,
        pid,
        cli_session_id: SESSION.into(),
        transcript: log.to_string_lossy().into_owned(),
        ended: false,
        event: None,
        facts: Default::default(),
        terminal: Some(PANE.into()),
        token: None,
        cwd: "/tmp".into(),
    })
    .unwrap();
    wait_for_turn(&h, PANE, "one", Status::Review);
    if initial.is_some() {
        wait_screen(&h, "READY");
    }
    h
}

fn said_file(h: &Host) -> PathBuf {
    h.root.join("said")
}

fn said(h: &Host) -> String {
    fs::read_to_string(said_file(h)).unwrap_or_default()
}

/// What a card showing the pane now would send.
fn say(h: &Host, text: &str) -> Request {
    let w = h.workspace();
    let s = w.current_agent(PANE).unwrap();
    Request::Once {
        request: RequestId::fresh(),
        inner: Box::new(Request::ControlAgent {
            id: PANE.into(),
            target: ControlTarget {
                session: s.id.clone(),
                turn: w.current_turn(&s.id).unwrap().into(),
            },
            action: AgentControl::Say {
                text: text.into(),
                idle_input: Some(w.review_input(&s.id).expect("a verified run")),
            },
        }),
    }
}

fn type_line(h: &Host, line: &str) {
    h.call(Request::SendInput {
        id: PANE.into(),
        bytes: format!("{line}\r").into_bytes(),
    })
    .unwrap();
    wait_for(h, "the typed line", |_| said(h).contains(line));
}

#[test]
fn a_reply_reaches_its_turn_once_however_often_it_is_resent() {
    let h = fixture();
    let reply = say(&h, "可以，你做吧");
    h.call(reply.clone()).unwrap();
    h.call(reply).unwrap();
    wait_for(&h, "the reply", |_| !said(&h).is_empty());
    assert_eq!(said(&h), "可以，你做吧\n");
}

#[test]
fn a_reply_to_an_earlier_turn_types_nothing() {
    let h = fixture();
    let reply = say(&h, "stale");
    append_turn(&h, "two", true);
    wait_for_turn(&h, PANE, "two", Status::Review);
    let refused = h.call(reply).unwrap_err().to_string();
    assert!(refused.contains("轮次已变"), "{refused}");
    assert_eq!(said(&h), "");
}

#[test]
fn a_reply_never_joins_what_was_typed_after_the_card_was_read() {
    let h = fixture();
    let reply = say(&h, "later");
    type_line(&h, "typed");
    let refused = h.call(reply).unwrap_err().to_string();
    assert!(refused.contains("又有新输入"), "{refused}");
    assert_eq!(said(&h), "typed\n");
}

fn wait_screen(h: &Host, text: &str) {
    wait_for(h, text, |_| {
        let Reply::Text(screen) = h
            .call(Request::ReadScreen {
                id: PANE.into(),
                rows: 24,
            })
            .unwrap()
        else {
            panic!("expected the screen")
        };
        screen.contains(text)
    });
}

#[test]
fn a_reply_never_joins_what_was_typed_before_the_card_was_read() {
    let h = fixture();
    h.call(Request::SendInput {
        id: PANE.into(),
        bytes: b"held:".to_vec(),
    })
    .unwrap();
    wait_screen(&h, "held:");
    assert_eq!(said(&h), "");
    let result = h.call(say(&h, "reply"));
    if result.is_ok() {
        wait_for(&h, "the submission", |_| !said(&h).is_empty());
        panic!("the terminal received {:?}", said(&h));
    }
    let refused = result.unwrap_err().to_string();
    assert!(refused.contains("没有发送"), "{refused}");
    // Let the user finish their own line, then reply on the same terminal.
    type_line(&h, "mine");
    wait_screen(&h, "held:mine");
    assert_eq!(said(&h), "held:mine\n");
    h.call(say(&h, "reply")).unwrap();
    wait_for(&h, "the separate reply", |_| said(&h).contains("reply"));
    assert_eq!(said(&h), "held:mine\nreply\n");
}

#[test]
fn a_reply_sees_a_draft_even_when_the_agent_prefilled_its_own_box() {
    let h = fixture_with_box(Some("1. held:"));
    let refused = h.call(say(&h, "reply")).unwrap_err().to_string();
    assert!(refused.contains("终端输入框里有没发的字"), "{refused}");
    assert!(!refused.contains("held:") && !refused.contains("没有确认发出"));
    assert_eq!(fs::read(h.root.join("got-codex")).unwrap(), b"");
}

#[test]
fn a_faint_suggestion_is_not_a_draft() {
    let h = fixture_with_box(Some("\x1b[7mr\x1b[27m\x1b[2mun the tests\x1b[22m"));
    h.call(say(&h, "reply")).unwrap();
    wait_for(&h, "paste and enter", |_| {
        fs::read(h.root.join("got-codex")).unwrap().ends_with(b"\r")
    });
    assert_eq!(
        fs::read(h.root.join("got-codex")).unwrap(),
        b"\x1b[200~reply\x1b[201~\r"
    );
}

#[test]
fn a_reply_never_answers_a_menu() {
    let h = fixture();
    type_line(&h, "menu");
    wait_screen(&h, "production");
    let refused = h.call(say(&h, "yes")).unwrap_err().to_string();
    assert!(
        refused.contains("菜单") || refused.contains("等你"),
        "{refused}"
    );
    assert_eq!(said(&h), "menu\n");
}

#[test]
fn a_reply_never_queues_behind_a_working_turn() {
    let h = fixture();
    append_turn(&h, "two", false);
    wait_for_turn(&h, PANE, "two", Status::Running);
    let refused = h.call(say(&h, "card")).unwrap_err().to_string();
    assert!(refused.contains("不再停在"), "{refused}");
    assert_eq!(said(&h), "");
}
