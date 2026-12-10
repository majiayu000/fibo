use super::*;
use fibo_core::{
    content::now,
    status::{of, Status},
};
use std::io::Write;

const SESSION: &str = "review-fixture";

fn transcript(h: &Host) -> PathBuf {
    h.root.join("logs/codex/review.jsonl")
}

fn append_turn(h: &Host, key: &str, finished: bool) {
    let mut out = fs::OpenOptions::new()
        .append(true)
        .open(transcript(h))
        .unwrap();
    let mut events = vec![
        serde_json::json!({"type":"task_started","turn_id":key}),
        serde_json::json!({"type":"user_message","message":format!("review {key}")}),
    ];
    if finished {
        events.push(
            serde_json::json!({"type":"task_complete","turn_id":key,"last_agent_message":"done"}),
        );
    }
    for payload in events {
        writeln!(
            out,
            "{}",
            serde_json::json!({"type":"event_msg","timestamp":now(),"payload":payload})
        )
        .unwrap();
    }
}

fn pane(h: &Host, id: &str) {
    let codex = h.root.join("codex");
    let pid_file = h.root.join(format!("{id}.pid"));
    let script = format!(
        "echo $$ > {}; read -r line",
        shell_quote(&pid_file.to_string_lossy())
    );
    h.call(h.launch(
        id,
        &format!(
            "exec {} -c {}",
            shell_quote(&codex.to_string_lossy()),
            shell_quote(&script)
        ),
    ))
    .unwrap();
    h.call(Request::Edit {
        request: None,
        edit: Edit::CreateTab {
            tab: Tab {
                id: format!("{id}-tab"),
                space: "s".into(),
                title: id.into(),
                layout: Some(Layout::Leaf(id.into())),
                default_task: None,
            },
        },
    })
    .unwrap();
    let pid = wait_file(&pid_file).trim().parse().unwrap();
    h.call(Request::Hook {
        runtime: Agent::Codex,
        pid,
        cli_session_id: SESSION.into(),
        transcript: transcript(h).to_string_lossy().into_owned(),
        ended: false,
        event: None,
        facts: Default::default(),
        terminal: Some(id.into()),
        token: None,
        cwd: "/tmp".into(),
    })
    .unwrap();
}

fn fixture() -> Host {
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
    std::os::unix::fs::symlink("/bin/sh", h.root.join("codex")).unwrap();
    pane(&h, "first");
    wait_for_turn(&h, "first", "one", Status::Review);
    h
}

fn wait_for_turn(h: &Host, terminal: &str, turn: &str, status: Status) {
    wait_for(h, "expected review fixture turn and status", |w| {
        w.current_agent(terminal)
            .is_some_and(|s| w.current_turn(&s.id) == Some(turn) && of(w, s, now()) == status)
    });
}

fn completion(w: &Workspace, terminal: &str) -> Request {
    let session = w.current_agent(terminal).unwrap();
    Request::Edit {
        request: Some(RequestId::fresh()),
        edit: Edit::CompleteReview {
            id: session.id.clone(),
            seen: w.seen_session(session),
            version: w.session_outcome_version(&session.id).unwrap(),
            terminal: Some(terminal.into()),
        },
    }
}

#[test]
fn a_refused_review_never_closes_another_clients_finished_turn() {
    let h = fixture();
    let review = completion(&h.workspace(), "first");
    append_turn(&h, "two", false);
    wait_for_turn(&h, "first", "two", Status::Running);
    assert!(h.call(review.clone()).is_err());
    assert!(h.workspace().terminal_tab("first").is_some());
    let fresh = completion(&h.workspace(), "first");
    // A request that sees the new turn but sends during it must still be refused.
    assert!(h.call(fresh).is_err());
    append_turn(&h, "three", true);
    wait_for_turn(&h, "first", "three", Status::Review);
    let id = h.workspace().current_agent("first").unwrap().id.clone();
    h.call(Request::Edit {
        request: Some(RequestId::fresh()),
        edit: Edit::SetOutcome {
            id,
            outcome: Outcome::Completed,
            seen: None,
        },
    })
    .unwrap();
    assert!(
        h.call(review).is_err(),
        "a refusal is replayed after another client's completion"
    );
    let final_state = h.workspace();
    assert!(final_state.terminal_tab("first").is_some());
    assert_eq!(
        final_state.current_agent("first").unwrap().outcome,
        Outcome::Completed
    );
    eprintln!(
        "late replay remains refused, and turn three's completed terminal first is still live"
    );
}

#[test]
fn an_accepted_review_closes_only_the_seen_pane_and_is_replayable_after_a_lost_reply() {
    let h = fixture();
    let from_first = completion(&h.workspace(), "first");
    h.call(Request::Edit {
        request: None,
        edit: Edit::ClosePane {
            terminal: "first".into(),
        },
    })
    .unwrap();
    wait_for(&h, "old terminal stopped", |w| {
        !w.terminals
            .iter()
            .any(|t| t.id == "first" && t.state == ProcessState::Running)
    });
    pane(&h, "second");
    wait_for_turn(&h, "second", "one", Status::Review);
    assert!(
        h.call(from_first).is_err(),
        "same turn, different live binding"
    );
    assert!(h.workspace().terminal_tab("second").is_some());
    let request = completion(&h.workspace(), "second");
    let mut stream = UnixStream::connect(h.socket()).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    send(&mut stream, CONTROL, &Request::Hello { major: MAJOR }).unwrap();
    assert!(matches!(
        receive::<Reply>(&mut stream).unwrap(),
        Reply::Hello { .. }
    ));
    send(&mut stream, CONTROL, &request).unwrap();
    drop(stream);
    wait_for(
        &h,
        "one edit completes and removes the accepted terminal",
        |w| {
            w.terminal_tab("second").is_none()
                && w.agent_sessions[0].outcome == Outcome::Completed
                && !w
                    .terminals
                    .iter()
                    .any(|t| t.id == "second" && t.state == ProcessState::Running)
        },
    );
    let Reply::Workspace(w) = h.call(request).unwrap() else {
        panic!("replay lacks a workspace receipt")
    };
    assert!(w.terminal_tab("second").is_none());
    assert_eq!(
        w.outcome_history
            .iter()
            .filter(|e| e.after == Outcome::Completed)
            .count(),
        1
    );
    eprintln!(
        "replacement pane stayed open after stale request, valid edit closed it once and replayed its receipt"
    );
}
