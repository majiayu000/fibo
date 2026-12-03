use super::*;

#[test]
fn restart_drops_retired_work_but_keeps_history_and_the_current_root() {
    let f = Fixture::new();
    let old = f.0.join("logs");
    let new = f.0.join("log");
    let blocked = old.join("blocked");
    let readable = old.join("readable");
    fs::create_dir_all(&new).unwrap();
    fs::write(old.join("history.jsonl"), line("history")).unwrap();

    let mut first = f.index();
    let checkpoint = first.initialize().unwrap();
    first.bootstrap().unwrap();
    fs::write(&blocked, "directory was replaced by a file").unwrap();
    fs::create_dir_all(&readable).unwrap();
    fs::write(readable.join("retired.jsonl"), line("retired")).unwrap();
    first.queue_recovery(&[blocked, readable]).unwrap();
    assert_eq!(first.recovery_scopes().unwrap().len(), 2);
    drop(first);

    fs::write(new.join("current.jsonl"), line("current")).unwrap();
    let mut next = Index::open(&f.0, vec![(Agent::Codex, new.clone())]).unwrap();
    assert_eq!(next.initialize().unwrap(), checkpoint);
    assert_eq!(next.recovery_scopes().unwrap(), [new]);
    next.bootstrap().unwrap();
    let mut ids: Vec<_> = next
        .cached()
        .unwrap()
        .into_iter()
        .map(|t| t.cli_id)
        .collect();
    ids.sort();
    assert_eq!(ids, ["current", "history"]);
}

#[test]
fn restart_can_seed_the_same_path_for_a_different_runtime() {
    let f = Fixture::new();
    let path = f.0.join("logs");
    let mut first = f.index();
    first.initialize().unwrap();
    // The old process exits before its first walk. The new walk must survive the same
    // directory already being queued under the old runtime.
    drop(first);

    fs::write(
        path.join("claude.jsonl"),
        concat!(
            r#"{"type":"user","sessionId":"claude-next","cwd":"/tmp","message":{"role":"user","content":"hello"}}"#,
            "\n"
        ),
    )
    .unwrap();
    let mut next = Index::open(&f.0, vec![(Agent::Claude, path)]).unwrap();
    next.initialize().unwrap();
    next.bootstrap().unwrap();
    let imported = next.cached().unwrap();
    assert_eq!(imported.len(), 1);
    assert_eq!(imported[0].cli_id, "claude-next");
    assert_eq!(imported[0].runtime, Agent::Claude);
}

#[test]
fn restart_keeps_work_covered_by_another_root_for_the_same_runtime() {
    let f = Fixture::new();
    let parent = f.0.join("logs");
    let nested = parent.join("nested");
    let pending = nested.join("pending");
    let mut first = Index::open(
        &f.0,
        vec![
            (Agent::Codex, nested.clone()),
            (Agent::Claude, parent.clone()),
        ],
    )
    .unwrap();
    first.initialize().unwrap();
    first.bootstrap().unwrap();
    first
        .queue_recovery(std::slice::from_ref(&pending))
        .unwrap();
    drop(first);

    fs::create_dir_all(&pending).unwrap();
    fs::write(pending.join("codex.jsonl"), line("still-configured")).unwrap();
    let mut next =
        Index::open(&f.0, vec![(Agent::Claude, parent), (Agent::Codex, nested)]).unwrap();
    next.initialize().unwrap();
    assert_eq!(next.recovery_scopes().unwrap(), [pending]);
    next.bootstrap().unwrap();
    let imported = next.cached().unwrap();
    assert_eq!(imported.len(), 1);
    assert_eq!(imported[0].cli_id, "still-configured");
    assert_eq!(imported[0].runtime, Agent::Codex);
}
