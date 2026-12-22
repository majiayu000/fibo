//! A recovered shared-daemon transcript belongs to the CLI drawing it. A distinct
//! enclosing CLI can still own the resume that opened that pane.
use super::{restart_binding::take_over, *};
use std::fs::{self, OpenOptions};
#[path = "../support/running.rs"]
mod running;

fn launch(h: &Host, terminal: &str, script: &str, resume: &str) -> Request {
    launch_with_start(
        h,
        terminal,
        script,
        AgentStart::resuming(Agent::Codex, resume),
    )
}

fn launch_with_start(h: &Host, terminal: &str, script: &str, start: AgentStart) -> Request {
    let Request::Launch {
        id,
        space,
        argv,
        cols,
        rows,
        scheme,
        colors,
        ..
    } = h.launch(terminal, script)
    else {
        unreachable!()
    };
    Request::LaunchTab {
        tab: Tab {
            id: format!("{terminal}-tab"),
            space: space.clone(),
            default_task: None,
            title: String::new(),
            layout: Some(fibo_core::layout::Layout::Leaf(id.clone())),
        },
        task_to_start: None,
        launch: Box::new(Request::Launch {
            id,
            space,
            argv,
            cwd: h.root.to_string_lossy().into_owned(),
            cols,
            rows,
            scheme,
            colors,
            start: Some(start),
        }),
    }
}

#[test]
fn continue_preserves_a_failed_resume_and_reopens_the_ready_one_after_takeover() {
    let mut h = Host::start();
    h.setup();
    let [cli_id] = ids();
    let logs = h.root.join("logs/claude");
    fs::create_dir_all(&logs).unwrap();
    let at = fibo_core::content::now();
    let row = serde_json::json!({
        "type":"user", "sessionId":cli_id, "uuid":"u0", "cwd":"/tmp",
        "entrypoint":"cli", "userType":"external", "timestamp":at,
        "message":{"content":"old finished work"},
    });
    let reply = serde_json::json!({
        "type":"assistant", "sessionId":cli_id, "uuid":"a0", "timestamp":at,
        "message":{"stop_reason":"end_turn","content":[{"type":"text","text":"Done."}]},
    });
    fs::write(
        logs.join(format!("{cli_id}.jsonl")),
        format!("{row}\n{reply}\n"),
    )
    .unwrap();
    wait_for(&h, "old conversation was indexed", |w| {
        w.agent_sessions.iter().any(|s| s.cli_session_id == cli_id)
    });
    let w = h.workspace();
    let sid = w
        .agent_sessions
        .iter()
        .find(|s| s.cli_session_id == cli_id)
        .unwrap()
        .id
        .clone();
    let edit = Request::Edit {
        request: None,
        edit: Edit::SetOutcome {
            id: sid.clone(),
            outcome: Outcome::Completed,
            seen: None,
        },
    };
    h.call(edit).unwrap();
    let w = h.workspace();
    let start = w.resume_start(w.agent_sessions.iter().find(|s| s.id == sid).unwrap(), true);

    h.call(launch_with_start(&h, "failed", "exit 42", start.clone()))
        .unwrap();
    wait_for(&h, "the resume adapter failed", |w| {
        w.terminals
            .iter()
            .any(|t| t.id == "failed" && t.exit_code == Some(42))
    });
    let before = h.workspace();
    assert_eq!(
        before.outcome_history.last(&sid).unwrap().after,
        Outcome::Completed
    );
    assert!(before.current_agent("failed").is_none());

    let claude = h.root.join("claude");
    std::os::unix::fs::symlink("/bin/sh", &claude).unwrap();
    let gate = h.root.join("resume-input-ready");
    let script = format!(
        "while [ ! -e {} ]; do sleep 0.1; done; printf '❯ \\n? for shortcuts\\n'; read -r line",
        shell_quote(&gate.to_string_lossy()),
    );
    let command = format!(
        "exec {} -c {} fixture --resume {cli_id}",
        shell_quote(&claude.to_string_lossy()),
        shell_quote(&script),
    );
    h.call(launch_with_start(&h, "resumed", &command, start.clone()))
        .unwrap();
    wait_for(
        &h,
        "the process named its conversation before drawing input",
        |w| current_is(w, "resumed", &cli_id),
    );
    assert_eq!(
        h.workspace().outcome_history.last(&sid).unwrap().after,
        Outcome::Completed
    );
    h.child = take_over(&mut h);
    let adopted = h.workspace();
    assert_eq!(
        adopted.agent_starts["resumed"].reopen_after,
        start.reopen_after
    );
    assert_eq!(
        adopted.outcome_history.last(&sid).unwrap().after,
        Outcome::Completed
    );
    fs::write(gate, "").unwrap();
    wait_for(&h, "only the ready resumed conversation reopened", |w| {
        current_is(w, "resumed", &cli_id)
            && w.outcome_history
                .last(&sid)
                .is_some_and(|change| change.after == Outcome::Open)
    });
    let done = h.workspace();
    assert_eq!(
        done.outcome_history
            .iter()
            .filter(|change| change.session == sid)
            .count(),
        2
    );
    assert!(!done.agent_starts.contains_key("resumed"));
}

#[test]
fn recovering_the_nested_codex_keeps_the_original_resume_reserved() {
    let mut h = Host::start();
    h.setup();
    let logs = h.root.join("logs/codex");
    fs::create_dir_all(&logs).unwrap();
    let canonical = fs::canonicalize(&h.root).unwrap();
    let db = canonical.join("workbench.sqlite");
    let [original, nested] = ids();
    let transcript = canonical.join("logs/codex/nested.jsonl");
    let prompt = "The nested Codex thread shows its own independent prompt";
    let now = fibo_core::content::now();
    // The transcript is logically newer than the CLI start, even though the fixture
    // writes it ahead of time to model an event skipped by the filesystem subscription.
    // Startup reconciliation can make it visible as history before it owns a pane.
    let log_time = now + 60;
    wait_for(&h, "log subscription bootstrapped", |_| {
        recognition(&h).phase == RecognitionPhase::Healthy
    });
    h.child.kill_tree();
    h.child.wait().unwrap();
    let rows = [
        serde_json::json!({"type":"session_meta","payload":{"id":nested,"cwd":canonical,"source":"cli","originator":"codex-tui"}}),
        serde_json::json!({"timestamp":log_time,"type":"event_msg","payload":{"type":"task_started","turn_id":"nested"}}),
        serde_json::json!({"timestamp":log_time,"type":"event_msg","payload":{"type":"user_message","message":prompt}}),
        // Put the prompt before the initial 128 KiB tail so registry recovery can backfill it.
        serde_json::json!({"timestamp":log_time,"type":"event_msg","payload":{"type":"agent_message","message":"x".repeat(129 * 1024)}}),
    ];
    fs::write(
        &transcript,
        rows.into_iter()
            .map(|row| format!("{row}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let _open_writer = OpenOptions::new().append(true).open(&transcript).unwrap();
    let file = OpenOptions::new().write(true).open(&transcript).unwrap();
    file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(log_time))
        .unwrap();
    // Let Darwin assign the existing events before starting a watcher at this cursor.
    std::thread::sleep(Duration::from_millis(400));
    let durable = rusqlite::Connection::open(&db).unwrap();
    durable.execute("DELETE FROM log_scan_dirs", []).unwrap();
    assert_eq!(
        durable
            .execute(
                "UPDATE log_index SET event_id=?1 WHERE id=1",
                [i64::try_from(fibo_platform::file_watch::Watch::current_id()).unwrap()],
            )
            .unwrap(),
        1
    );
    h.child = fixture_command(&h.root).spawn_tied().unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    while h.call(Request::Workspace).is_err() || recognition(&h).phase != RecognitionPhase::Healthy
    {
        assert!(Instant::now() < until, "cannot reopen the seeded workspace");
        std::thread::sleep(Duration::from_millis(50));
    }
    // Model an older partial index missing the user record, as in codex_first_turn_tests.
    // A queued file event can otherwise match the screen even after Healthy. Keep the
    // actual transcript and any indexed history; the registry restores the missing row.
    durable
        .execute(
            "DELETE FROM session_records WHERE path=?1 AND kind='user' AND text=?2",
            rusqlite::params![transcript.to_string_lossy(), prompt],
        )
        .unwrap();

    let cli = h.root.join("codex");
    std::os::unix::fs::symlink("/bin/sh", &cli).unwrap();
    let q = |name| shell_quote(&h.root.join(name).to_string_lossy());
    let hold = "while :; do sleep 1; done";
    let child = format!(
        "printf '%s' $$ > {}; printf '› %s\\n' {}; {hold}",
        q("nested-pid"),
        shell_quote(prompt)
    );
    let parent = format!(
        "printf '%s' $$ > {}; {} -c {}; {hold}",
        q("original-pid"),
        q("codex"),
        shell_quote(&child)
    );
    let first = format!(
        "{} -c {} resume {}; {hold}",
        q("codex"),
        shell_quote(&parent),
        original
    );
    h.call(launch(&h, "initial-a", &first, &original)).unwrap();
    let a_pid: i32 = wait_file(&h.root.join("original-pid")).parse().unwrap();
    let b_pid: i32 = wait_file(&h.root.join("nested-pid")).parse().unwrap();
    assert_ne!(a_pid, b_pid);
    let shown = format!("› {prompt}");
    wait_for(&h, "the nested process drew its prompt", |_| {
        matches!(h.call(Request::ReadScreen { id: "initial-a".into(), rows: 24 }),
            Ok(Reply::Text(text)) if text.trim_end() == shown)
    });
    assert_eq!(
        [a_pid, b_pid].map(fibo_platform::process::exists),
        [true, true]
    );
    let retried = format!(
        "{} -c {} resume {}",
        q("codex"),
        shell_quote(hold),
        original
    );
    let retry = |h: &Host| launch(h, "retry-a", &retried, &original);
    let before = h.workspace();
    assert!(!before.agent_sessions.iter().any(|session| {
        session.terminal.as_deref() == Some("initial-a") && session.cli_session_id == nested
    }));
    let saved = before.agent_starts["initial-a"].clone();
    assert_eq!(saved.resume.as_deref(), Some(original.as_str()));
    assert!(h.call(retry(&h)).is_err());

    let registry = rusqlite::Connection::open(canonical.join("logs/state_5.sqlite")).unwrap();
    registry.execute_batch("CREATE TABLE threads (id TEXT PRIMARY KEY, rollout_path TEXT, cwd TEXT, updated_at INTEGER, archived INTEGER, source TEXT)").unwrap();
    registry
        .execute(
            "INSERT INTO threads VALUES (?1, ?2, ?3, ?4, 0, 'cli')",
            rusqlite::params![
                nested,
                transcript.to_string_lossy(),
                canonical.to_string_lossy(),
                log_time as i64,
            ],
        )
        .unwrap();
    drop(registry);

    h.child = take_over(&mut h);
    wait_for(&h, "startup recovered B onto the original PTY", |w| {
        current_is(w, "initial-a", &nested)
    });
    assert_eq!(h.workspace().agent_starts.get("initial-a"), Some(&saved));
    assert!(h.call(retry(&h)).is_err());
    assert_eq!(h.workspace().tabs.len(), 1);

    h.child = take_over(&mut h);
    assert_eq!(h.workspace().agent_starts.get("initial-a"), Some(&saved));
    assert!(h.call(retry(&h)).is_err());
    assert!(fibo_platform::process::exists(a_pid));
    assert!(fibo_platform::process::exists(b_pid));

    assert!(Command::new("/bin/kill")
        .args(["-KILL", &a_pid.to_string()])
        .status()
        .unwrap()
        .success());
    wait_for(&h, "original exit released only A", |w| {
        !w.agent_starts.contains_key("initial-a") && current_is(w, "initial-a", &nested)
    });
    assert!(!running::running(a_pid));
    assert!(fibo_platform::process::exists(b_pid));
    assert!(matches!(h.call(retry(&h)).unwrap(), Reply::Workspace(_)));
    assert_eq!(h.workspace().tabs.len(), 2);
}
