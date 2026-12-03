use super::*;
use std::io::Write;

fn append_turn(log: &std::path::Path, key: &str, at: u64) {
    let mut f = fs::OpenOptions::new().append(true).open(log).unwrap();
    for data in [
        serde_json::json!({"type":"task_started","turn_id":key}),
        serde_json::json!({"type":"user_message","message": format!("fixture {key}")}),
        serde_json::json!({"type":"task_complete","turn_id":key,"last_agent_message":"done"}),
    ] {
        writeln!(
            f,
            "{}",
            serde_json::json!({"type":"event_msg","timestamp":at,"payload":data})
        )
        .unwrap();
    }
}

fn eventually<T>(reason: &str, mut read: impl FnMut() -> Option<T>) -> T {
    let until = Instant::now() + Duration::from_secs(12);
    loop {
        if let Some(value) = read() {
            return value;
        }
        assert!(Instant::now() < until, "{reason}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn observed(h: &Host, key: &str, outcome: Outcome) -> Option<Workspace> {
    let Reply::Workspace(w) = h.call(Request::Workspace).ok()? else {
        return None;
    };
    w.agent_sessions
        .iter()
        .any(|s| s.outcome == outcome && w.current_turn(&s.id) == Some(key))
        .then_some(w)
}

fn complete(h: &Host, w: &Workspace) {
    let id = w.agent_sessions[0].id.clone();
    let mut edit = Edit::SetOutcome {
        id,
        outcome: Outcome::Completed,
        seen: None,
    };
    w.stamp(&mut edit);
    h.call(Request::Edit {
        request: Some(RequestId::fresh()),
        edit,
    })
    .unwrap();
}

fn restart(h: &mut Host) {
    h.child.kill().unwrap();
    h.child.wait().unwrap();
    h.child = fixture_command(&h.root)
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn_tied()
        .unwrap();
}

fn scenario(restart_after_failure: bool, settle_after_index: bool) {
    let mut h = Host::start();
    let root = h.root.join("logs/codex");
    fs::create_dir_all(&root).unwrap();
    let log = root.join("example.jsonl");
    fs::write(
        &log,
        format!(
            "{}\n",
            serde_json::json!({"type":"session_meta","payload":{
            "id":"example","cwd":h.root,"source":"cli","originator":"codex-tui"}})
        ),
    )
    .unwrap();
    let at = fibo_core::content::now();
    append_turn(&log, "one", at);
    let w = eventually("initial turn", || observed(&h, "one", Outcome::Open));
    if !settle_after_index {
        complete(&h, &w);
    }
    let db = rusqlite::Connection::open(h.root.join("workbench.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject_reopening BEFORE UPDATE OF revision ON meta
         WHEN (SELECT outcome FROM agent_sessions WHERE cli_session_id='example') = 'Open'
         BEGIN SELECT RAISE(ABORT, 'fixture projection failure'); END",
    )
    .unwrap();
    append_turn(&log, "two", at);
    eventually("indexed turn two", || {
        let current: String = db
            .query_row(
                "SELECT json_extract(projection,'$.turn_key') FROM session_content",
                [],
                |r| r.get(0),
            )
            .ok()?;
        (current == "two").then_some(())
    });
    if settle_after_index {
        let old = observed(&h, "one", Outcome::Open).expect("workspace still shows turn one");
        complete(&h, &old);
    }
    assert!(observed(&h, "one", Outcome::Completed).is_some());
    eprintln!("index advanced to two while workspace kept one / Completed");
    if restart_after_failure {
        h.child.kill().unwrap();
        h.child.wait().unwrap();
    }
    db.execute_batch("DROP TRIGGER reject_reopening").unwrap();
    if restart_after_failure {
        h.child = fixture_command(&h.root)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn_tied()
            .unwrap();
    }
    let w = eventually(
        "settlement did not recover without another log record",
        || observed(&h, "two", Outcome::Open),
    );
    assert_eq!(
        w.outcome_history
            .iter()
            .filter(|c| c.after == Outcome::Open)
            .count(),
        1
    );
    eprintln!("recovered two / Open with one history event (restart={restart_after_failure})");
    complete(&h, &w);
    restart(&mut h);
    let latest = eventually("the newer decision was not retained", || {
        observed(&h, "two", Outcome::Completed)
    });
    assert_eq!(latest.outcome_history.len(), 3);
}

#[test]
fn a_settlement_recovers_when_indexing_already_committed_before_restart() {
    scenario(true, false);
}

#[test]
fn a_settlement_recovers_without_another_file_event() {
    scenario(false, false);
}

#[test]
fn a_decision_made_on_the_old_view_leaves_the_already_indexed_turn_open() {
    scenario(true, true);
}
