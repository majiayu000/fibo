use super::*;
use std::time::Instant;

fn log(cli_id: &str, updated: u64) -> Transcript {
    Transcript {
        runtime: Agent::Claude,
        cli_id: cli_id.into(),
        path: format!("/logs/{cli_id}.jsonl"),
        cwd: "/w".into(),
        updated,
    }
}

#[test]
fn a_continuation_needs_a_current_owner_its_terminal_and_a_matching_card() {
    for (current, terminal, target) in [
        (false, Some("previous"), Some("next")),
        (false, None, Some("next")),
        (true, None, Some("next")),
        (true, Some("missing"), None),
        (true, Some("missing"), Some("unknown")),
    ] {
        let mut workspace = Workspace::default();
        let mut from = observation(&log("from", 10), terminal.map(str::to_owned));
        from.current = current;
        if let Some(to) = target {
            workspace.content.insert(
                from.id.clone(),
                fibo_core::content::Content {
                    continued_in: to.into(),
                    ..Default::default()
                }
                .into(),
            );
        }
        workspace.agent_sessions.push(from.into());
        let before = serde_json::to_value(&workspace).unwrap();
        follow_continued(&mut workspace, &[log("next", 20)]).unwrap();
        assert_eq!(serde_json::to_value(&workspace).unwrap(), before);
    }
}

#[test]
fn a_continuation_can_bind_an_existing_external_conversation() {
    let mut workspace = Workspace::default();
    workspace.terminals.push(fibo_core::model::Terminal {
        id: "pane".into(),
        space: "space".into(),
        argv: vec!["shell".into()],
        cwd: "/w".into(),
        pid: Some(100),
        state: ProcessState::Running,
        exit_code: None,
        error: None,
    });
    let mut owner = bound(&log("owner", 10), "pane".into(), Binding::Hook);
    owner.task = Some("todo".into());
    let target = log("next", 20);
    let external = observation(&target, None);
    workspace.content.insert(
        owner.id.clone(),
        fibo_core::content::Content {
            continued_in: target.cli_id.clone(),
            ..Default::default()
        }
        .into(),
    );
    workspace.agent_sessions = vec![owner.into(), external.into()];
    let mut expected = workspace.clone();
    expected.agent_sessions[0].current = false;
    expected.agent_sessions[1].binding = Some(Binding::Continued);
    expected.agent_sessions[1].terminal = Some("pane".into());
    expected.agent_sessions[1].current = true;
    expected.agent_sessions[1].task = Some("todo".into());
    expected.revision += 1;
    follow_continued(&mut workspace, &[target]).unwrap();
    assert_eq!(
        serde_json::to_value(workspace).unwrap(),
        serde_json::to_value(expected).unwrap()
    );
}

/// Undoing the skip in `reconcile` observes every known log on each refresh again: 42 ms
/// under the host lock on a long-used install (4478 sessions, 9648 logs).
#[test]
fn a_log_that_did_not_move_is_not_observed_again() {
    let mut w = Workspace::default();
    let logs: Vec<_> = (0..3).map(|i| log(&format!("c{i}"), 10)).collect();
    for t in &logs {
        w.observe_agent(observation(t, None)).unwrap();
    }
    let revision = w.revision;
    reconcile(&mut w, &logs, &[], &HashMap::new()).unwrap();
    assert_eq!(w.revision, revision);
    let moved = [log("c1", 20), log("c2", 5)];
    reconcile(&mut w, &moved, &[], &HashMap::new()).unwrap();
    assert_eq!(w.revision, revision + 1);
    let updated = |id: &str| {
        w.agent_sessions
            .iter()
            .find(|s| s.cli_session_id == id)
            .unwrap()
            .updated
    };
    assert_eq!((updated("c1"), updated("c2")), (20, 10));
}

#[test]
fn one_log_refresh_matches_the_batch_for_duplicate_cli_ids() {
    let mut workspace = Workspace::default();
    let claude = log("collision", 10);
    let codex = Transcript {
        runtime: Agent::Codex,
        path: "/codex/collision.jsonl".into(),
        ..claude.clone()
    };
    // Match the first row of the right runtime, even if imported data contains duplicates.
    for t in [&codex, &claude, &claude] {
        workspace.append_unbound_agent(observation(t, None));
    }
    workspace.agent_sessions[1].outcome = Outcome::Completed;
    let before = workspace.clone();
    let refresh = |w: &mut Workspace, logs: &[Transcript]| {
        reconcile(w, logs, &[], &HashMap::new()).unwrap();
    };
    refresh(&mut workspace, &[]);
    refresh(&mut workspace, std::slice::from_ref(&claude));
    assert_eq!(workspace.revision, before.revision);

    // Moving a file can leave its timestamp unchanged.
    let moved = Transcript {
        path: "/renamed/collision.jsonl".into(),
        cwd: "/renamed".into(),
        ..claude
    };
    let mut batch = before.clone();
    refresh(&mut batch, &[moved.clone(), log("unknown", 20)]);
    refresh(&mut workspace, std::slice::from_ref(&moved));

    assert_eq!(workspace.revision, before.revision + 1);
    assert_eq!(workspace.revision, batch.revision);
    assert_eq!(workspace.agent_sessions, batch.agent_sessions);
    let [other_runtime, updated, duplicate] = workspace.agent_sessions.as_slice() else {
        panic!("metadata refresh changed the session count");
    };
    assert_eq!(other_runtime, &before.agent_sessions[0]);
    assert_eq!(duplicate, &before.agent_sessions[2]);
    assert_eq!(updated.id, before.agent_sessions[1].id);
    assert_eq!(updated.outcome, Outcome::Completed);
    assert_eq!(updated.transcript, moved.path);
    assert_eq!(updated.cwd, moved.cwd);
}

/// The loop before the skip, kept to check the new one against real data.
fn observe_all(w: &mut Workspace, transcripts: &[Transcript]) {
    let known: std::collections::HashSet<_> = w
        .agent_sessions
        .iter()
        .map(|s| (s.runtime, s.cli_session_id.clone()))
        .collect();
    for t in transcripts {
        if known.contains(&(t.runtime, t.cli_id.clone())) {
            w.observe_agent(observation(t, None)).unwrap();
        }
    }
}

/// What one `refresh_agents` costs while holding the host lock, on a copy of a real
/// install's store, and that skipping unmoved logs leaves the same sessions. By hand:
/// `MOORING_REFRESH_BENCH=<dir holding a copy of workbench.sqlite> cargo test --release -p fibo-host --lib refresh_bench -- --ignored --nocapture`.
#[test]
#[ignore]
fn refresh_bench() {
    let root = std::path::PathBuf::from(std::env::var("MOORING_REFRESH_BENCH").unwrap());
    let (_store, mut w) = crate::store::Store::open(&root).unwrap();
    let index = crate::log_index::Index::open(&root, vec![]).unwrap();
    fibo_core::retention::archive(&mut w, fibo_core::content::now(), &Default::default());
    let transcripts = index.cached().unwrap();
    println!(
        "sessions {} transcripts {}",
        w.agent_sessions.len(),
        transcripts.len()
    );
    // The host keeps what the last refresh made; measure the refresh after that one.
    let mut settled = w.clone();
    reconcile(&mut settled, &transcripts, &[], &HashMap::new()).unwrap();
    for _ in 0..5 {
        let mut old = settled.clone();
        let t = Instant::now();
        observe_all(&mut old, &transcripts);
        let before = t.elapsed();
        let mut new = settled.clone();
        let t = Instant::now();
        reconcile(&mut new, &transcripts, &[], &HashMap::new()).unwrap();
        let after = t.elapsed();
        println!("all logs {before:?}, moved logs only {after:?}");
        assert!(old.agent_sessions == new.agent_sessions && old.tabs == new.tabs);
    }
    // From the store as loaded, where logs have moved since it was saved.
    let (mut old, mut new) = (w.clone(), w.clone());
    observe_all(&mut old, &transcripts);
    let t = Instant::now();
    reconcile(&mut new, &transcripts, &[], &HashMap::new()).unwrap();
    println!("first refresh after start {:?}", t.elapsed());
    assert!(old.agent_sessions == new.agent_sessions && old.tabs == new.tabs);
}
