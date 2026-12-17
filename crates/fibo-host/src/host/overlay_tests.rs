use super::*;
use crate::program_status::Said;
use fibo_core::content::{Content, Turn};
use fibo_platform::local;
use std::sync::atomic::Ordering;

fn db_revision(root: &Path) -> u64 {
    let conn = rusqlite::Connection::open(root.join("workbench.sqlite")).unwrap();
    u64::try_from(
        conn.query_row("SELECT revision FROM meta WHERE id=1", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap(),
    )
    .unwrap()
}

fn claude_session(id: &str, terminal: &str) -> AgentSession {
    let mut s = super::super::tests::session(id, fibo_core::content::now(), Some(terminal), true);
    s.runtime = Agent::Claude;
    s
}

#[test]
fn a_done_report_cannot_authorize_closing_over_an_approval() {
    use fibo_core::status::{can_complete_review, of, Status};
    let (mut host, root) = super::super::tests::fixture();
    host.workspace = fibo_core::sample::every_state();
    let id = "pty-review";
    host.bind_process(std::process::id(), id, "review");
    let now = fibo_core::content::now();
    host.program_said(
        id,
        Some(Said {
            child_pending: false,
            state: "done".into(),
            kind: None,
            progress: None,
            app: "claude".into(),
            title: String::new(),
            msg: String::new(),
        }),
    )
    .unwrap();
    let text = include_str!("../../tests/fixtures/screens/claude/approval-bash.txt");
    let question = crate::screen_rules::explain(crate::screen_rules::bundled(Agent::Claude), text);
    assert!(question.waiting() && question.approval().is_some());
    host.set_screen_wait(id, Some(question)).unwrap();
    let current = host.snapshot();
    let s = current.current_agent(id).unwrap();
    assert_eq!(of(&current, s, now), Status::Review);
    assert!(!can_complete_review(&current, s, now));
    assert!(fibo_core::status::can_revert_turn(&current, s, now));
    assert!(!host.workspace.content.get(&s.id).unwrap().live_pending);
    host.set_screen_wait(id, None).unwrap();
    let cleared = host.snapshot();
    assert!(can_complete_review(
        &cleared,
        cleared.current_agent(id).unwrap(),
        now
    ));
    drop(host);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn pure_overlay_updates_bump_revision_and_notify_without_sqlite_writes() {
    let (mut host, root) = super::super::tests::fixture();
    host.workspace.terminals.push(Terminal {
        id: "t".into(),
        space: "s".into(),
        argv: vec!["claude".into()],
        cwd: "/tmp".into(),
        pid: Some(1),
        state: ProcessState::Running,
        exit_code: None,
        error: None,
    });
    host.workspace.agent_sessions = vec![claude_session("live", "t").into()];
    host.workspace
        .content
        .insert("live".into(), Arc::new(Content::default()));
    let initial_rev = host.workspace.revision;
    let initial_db_rev = db_revision(&root);
    let commits = host.store.count_commits();

    let shared = Arc::new(Mutex::new(host));
    let (rec_server, mut rec_client) = local::Stream::pair().unwrap();
    let (ev_server, mut ev_client) = local::Stream::pair().unwrap();
    rec_client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    ev_client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();

    let rec_shared = Arc::clone(&shared);
    let rec_thread = thread::spawn(move || status::watch_recognition(rec_server, rec_shared, 1));
    let ev_shared = Arc::clone(&shared);
    let ev_thread = thread::spawn(move || events::subscribe(ev_server, ev_shared, 2));

    // Drain initial subscription snapshots.
    let Reply::Recognition(initial_status) = receive::<Reply>(&mut rec_client).unwrap() else {
        panic!("expected initial recognition status");
    };
    assert_eq!(initial_status.workspace_revision, initial_rev);
    let Reply::Events(_) = receive::<Reply>(&mut ev_client).unwrap() else {
        panic!("expected initial events snapshot");
    };

    // Baseline brief delta.
    let mut hashes = fibo_core::workspace_delta::Hashes::default();
    let (_, mut base_idx) = lock(&shared)
        .unwrap()
        .brief(None, true, &mut hashes)
        .unwrap();

    // 1. set_screen_wait (question appears)
    let waiting = crate::screen_rules::explain(
        crate::screen_rules::bundled(Agent::Claude),
        "Do you want to continue?\n❯ 1. Yes\n  2. No",
    );
    assert!(waiting.waiting());
    lock(&shared)
        .unwrap()
        .set_screen_wait("t", Some(waiting))
        .unwrap();
    let rev1 = initial_rev + 1;
    assert_eq!(lock(&shared).unwrap().workspace.revision, rev1);
    assert_eq!(commits.load(Ordering::SeqCst), 0);
    let Reply::Recognition(s1) = receive::<Reply>(&mut rec_client).unwrap() else {
        panic!("expected recognition status after set_screen_wait");
    };
    assert_eq!(s1.workspace_revision, rev1);
    let Reply::Events(notices) = receive::<Reply>(&mut ev_client).unwrap() else {
        panic!("expected events after set_screen_wait");
    };
    assert!(
        notices.iter().any(|n| n.event == "approval"),
        "expected approval notice, got {notices:?}"
    );
    let (delta1, idx1) = lock(&shared)
        .unwrap()
        .brief(Some(&base_idx), true, &mut hashes)
        .unwrap();
    assert_eq!(delta1.rest.get("revision"), Some(&serde_json::json!(rev1)));
    assert_eq!(delta1.content["live"].turn, Turn::Waiting);
    base_idx = idx1;

    // 2. set_screen_wait (question cleared)
    lock(&shared).unwrap().set_screen_wait("t", None).unwrap();
    let rev2 = rev1 + 1;
    assert_eq!(lock(&shared).unwrap().workspace.revision, rev2);
    assert_eq!(commits.load(Ordering::SeqCst), 0);
    let Reply::Recognition(s2) = receive::<Reply>(&mut rec_client).unwrap() else {
        panic!("expected recognition status after clearing screen wait");
    };
    assert_eq!(s2.workspace_revision, rev2);
    let Reply::Events(notices) = receive::<Reply>(&mut ev_client).unwrap() else {
        panic!("expected events after clearing screen wait");
    };
    assert!(
        notices.iter().any(|n| n.event == "approval_gone"),
        "expected approval_gone notice, got {notices:?}"
    );

    // 3. title_changed (Claude spinning title)
    lock(&shared)
        .unwrap()
        .title_changed("t", "⠋ working")
        .unwrap();
    let rev3 = rev2 + 1;
    assert_eq!(lock(&shared).unwrap().workspace.revision, rev3);
    assert_eq!(commits.load(Ordering::SeqCst), 0);
    let Reply::Recognition(s3) = receive::<Reply>(&mut rec_client).unwrap() else {
        panic!("expected recognition status after title_changed");
    };
    assert_eq!(s3.workspace_revision, rev3);
    let (delta3, idx3) = lock(&shared)
        .unwrap()
        .brief(Some(&base_idx), true, &mut hashes)
        .unwrap();
    assert_eq!(delta3.rest.get("revision"), Some(&serde_json::json!(rev3)));
    assert_eq!(delta3.content["live"].turn, Turn::Running);
    base_idx = idx3;

    // 4. screen_busy (Claude ticking working line)
    lock(&shared)
        .unwrap()
        .screen_busy("t", "· Seasoning… (5s)")
        .unwrap();
    let rev4 = rev3 + 1;
    assert_eq!(lock(&shared).unwrap().workspace.revision, rev4);
    assert_eq!(commits.load(Ordering::SeqCst), 0);
    let Reply::Recognition(s4) = receive::<Reply>(&mut rec_client).unwrap() else {
        panic!("expected recognition status after screen_busy");
    };
    assert_eq!(s4.workspace_revision, rev4);

    // 5. program_said (turn state changes)
    lock(&shared)
        .unwrap()
        .program_said(
            "t",
            Some(Said {
                child_pending: false,
                state: "blocked".into(),
                kind: None,
                progress: None,
                app: "claude".into(),
                title: String::new(),
                msg: "Confirm?".into(),
            }),
        )
        .unwrap();
    let rev5 = rev4 + 1;
    assert_eq!(lock(&shared).unwrap().workspace.revision, rev5);
    assert_eq!(commits.load(Ordering::SeqCst), 0);
    let Reply::Recognition(s5) = receive::<Reply>(&mut rec_client).unwrap() else {
        panic!("expected recognition status after program_said");
    };
    assert_eq!(s5.workspace_revision, rev5);
    let (delta5, _) = lock(&shared)
        .unwrap()
        .brief(Some(&base_idx), true, &mut hashes)
        .unwrap();
    assert_eq!(delta5.rest.get("revision"), Some(&serde_json::json!(rev5)));
    assert_eq!(delta5.content["live"].turn, Turn::Waiting);
    assert_eq!(delta5.content["live"].signal, "程序上报");

    // SQLite meta.revision has never been written across all 5 pure overlay bumps.
    assert_eq!(commits.load(Ordering::SeqCst), 0);
    assert_eq!(db_revision(&root), initial_db_rev);

    // Next real persisted commit must strictly advance SQLite meta.revision beyond every
    // in-memory overlay revision and persist data intact across reopen.
    {
        let mut host = lock(&shared).unwrap();
        let mut next = host.workspace.clone();
        next.spaces.push(Space {
            id: "persisted".into(),
            name: "Persisted".into(),
            cwd: "/tmp".into(),
        });
        host.commit(next).unwrap();
        assert_eq!(host.workspace.revision, rev5 + 1);
    }
    assert_eq!(commits.load(Ordering::SeqCst), 1);
    assert_eq!(db_revision(&root), rev5 + 1);
    assert!(db_revision(&root) > rev5);

    drop(rec_client);
    drop(ev_client);
    let _ = rec_thread.join();
    let _ = ev_thread.join();
    drop(shared);

    let (_, reopened) = Store::open(&root).unwrap();
    assert!(reopened.revision > rev5 + 1);
    assert!(reopened.spaces.iter().any(|s| s.id == "persisted"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn overlay_bump_preserves_workspace_write_error_until_real_commit_succeeds() {
    let (mut host, root) = super::super::tests::fixture();
    host.workspace.agent_sessions = vec![claude_session("live", "t").into()];
    host.workspace
        .content
        .insert("live".into(), Arc::new(Content::default()));
    let mut next = host.workspace.clone();
    next.spaces.push(Space {
        id: "space-err".into(),
        name: "Err".into(),
        cwd: "/tmp".into(),
    });
    host.store.refuse_next_commit();
    assert!(host.commit(next.clone()).is_err());
    assert!(host.recognition.workspace_write_error.is_some());
    let rev_before = host.workspace.revision;

    let waiting = crate::screen_rules::explain(
        crate::screen_rules::bundled(Agent::Claude),
        "Do you want to continue?\n❯ 1. Yes\n  2. No",
    );
    host.set_screen_wait("t", Some(waiting)).unwrap();
    assert_eq!(host.workspace.revision, rev_before + 1);
    assert!(
        host.recognition.workspace_write_error.is_some(),
        "an in-memory overlay bump must not clear a persisted write error"
    );

    host.commit(next).unwrap();
    assert!(host.recognition.workspace_write_error.is_none());
    assert_eq!(host.workspace.revision, rev_before + 2);
    assert_eq!(db_revision(&root), rev_before + 2);
    drop(host);
    let _ = fs::remove_dir_all(root);
}

fn waiting_fixture() -> (Shared, std::path::PathBuf) {
    let (mut host, root) = super::super::tests::fixture();
    let logs = root.join("logs");
    fs::create_dir_all(&logs).unwrap();
    let logs = logs.canonicalize().unwrap();
    let log = logs.join("cli-1.jsonl");
    let now = fibo_core::content::now();
    let prompt = serde_json::json!({
        "type": "user",
        "sessionId": "cli-1",
        "cwd": "/tmp",
        "timestamp": now,
        "entrypoint": "cli",
        "userType": "external",
        "message": { "content": "check" }
    });
    fs::write(&log, format!("{prompt}\n")).unwrap();
    let mut idx = crate::log_index::Index::open(&root, vec![(Agent::Claude, logs)]).unwrap();
    idx.initialize().unwrap();
    let observed = idx.update(Agent::Claude, &log, true).unwrap().unwrap();
    idx.hook(
        Agent::Claude,
        &observed.cli_id,
        &observed.path,
        "PermissionRequest",
        &HookFacts::default(),
    )
    .unwrap();
    let card = idx
        .card_for(Agent::Claude, &observed.cli_id, &observed.path)
        .unwrap()
        .unwrap();
    assert!(card.waits_for_answer());

    let mut s = claude_session("live", "t");
    s.cli_session_id = observed.cli_id.clone();
    s.transcript = observed.path.clone();
    host.index = idx;
    host.workspace.agent_sessions = vec![s.into()];
    host.workspace.content.insert("live".into(), Arc::new(card));
    let waiting = crate::screen_rules::explain(
        crate::screen_rules::bundled(Agent::Claude),
        "Do you want to continue?\n❯ 1. Yes\n  2. No",
    );
    host.set_screen_wait("t", Some(waiting)).unwrap();

    let shared = Arc::new(Mutex::new(host));
    (shared, root)
}

#[test]
fn answer_screen_wait_records_answer_off_host_lock_and_clears_wait() {
    let (shared, root) = waiting_fixture();
    answer_screen_wait(&shared, "t", Instant::now()).unwrap();
    let host = lock(&shared).unwrap();
    assert!(!host.screen_waits.contains_key("t"));
    assert!(host.screen_answered.contains_key("t"));
    assert!(!host.workspace.content["live"].waits_for_answer());
    drop(host);
    drop(shared);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn host_status_and_association_do_not_block_during_index_phase1_read() {
    use std::io::Write;
    use std::sync::{atomic::AtomicBool, mpsc};

    let (mut host, root) = super::super::tests::fixture();
    let logs = root.join("logs");
    fs::create_dir_all(&logs).unwrap();
    let logs = logs.canonicalize().unwrap();
    let now = fibo_core::content::now();
    let write_prompt = |path: &Path, cli: &str, text: &str, at: u64| {
        let row = serde_json::json!({
            "type": "user",
            "sessionId": cli,
            "cwd": "/tmp",
            "timestamp": at,
            "entrypoint": "cli",
            "userType": "external",
            "message": { "content": text }
        });
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap()
            .write_all(format!("{row}\n").as_bytes())
            .unwrap();
    };
    let slow = logs.join("slow.jsonl");
    let other = logs.join("other.jsonl");
    write_prompt(&slow, "cli-slow", "first", now);
    write_prompt(&other, "cli-other", "hello", now);

    let mut index = crate::log_index::Index::open(&root, vec![(Agent::Claude, logs)]).unwrap();
    index.initialize().unwrap();
    let initial = index.update_many([slow.clone(), other.clone()], 1).unwrap();
    let other_t = initial
        .iter()
        .find(|t| t.cli_id == "cli-other")
        .unwrap()
        .clone();

    let mut s = claude_session("live-other", "t");
    s.cli_session_id = other_t.cli_id.clone();
    s.transcript = other_t.path.clone();
    s.binding = Some(Binding::Screen);
    host.index = index.fork_current().unwrap();
    host.workspace.agent_sessions = vec![s.into()];
    let shared = Arc::new(Mutex::new(host));

    // Append to `slow` so `update_many` enters Phase 1 disk reading.
    write_prompt(&slow, "cli-slow", "second", now + 1);
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let fired = Arc::new(AtomicBool::new(false));
    index.on_phase1_read = Some(Arc::new(move |_| {
        if !fired.swap(true, Ordering::SeqCst) {
            entered_tx.send(()).unwrap();
            let _ = release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5));
        }
    }));

    let reader = index.fork_current().unwrap();
    let slow_path = slow.clone();
    let worker = thread::spawn(move || {
        index.update_many([slow_path], 2).unwrap();
        index
    });

    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("worker must pause inside Phase 1");

    // Host status read, subagent release check, and association apply on another log must
    // all finish immediately while `worker` is paused inside Phase 1 disk I/O.
    assert!(matches!(
        client::dispatch(&shared, Request::RecognitionStatus).unwrap(),
        Reply::Recognition(_)
    ));
    screen_match::release_subagents(&shared, &reader).unwrap();
    let mut assoc = Association::default();
    assoc.apply(&shared, &reader, &[other_t]).unwrap();
    assert!(lock(&shared)
        .unwrap()
        .workspace
        .content
        .contains_key("live-other"));

    release_tx.send(()).unwrap();
    let index = worker.join().unwrap();
    let card = index
        .card_for(Agent::Claude, "cli-slow", &slow.to_string_lossy())
        .unwrap()
        .unwrap();
    assert_eq!(card.asks.len(), 2);

    drop(reader);
    drop(index);
    drop(shared);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_late_answer_leaves_the_next_wait_alone() {
    let (shared, root) = waiting_fixture();
    let pause = lock(&shared).unwrap().index.fork_current().unwrap();
    // Only control scheduling. The real fork shares the existing index gate.
    pause
        .with_gate_held(|| {
            let reader = Arc::clone(&shared);
            let worker = thread::spawn(move || answer_screen_wait(&reader, "t", Instant::now()));
            let cutoff = Instant::now() + Duration::from_secs(5);
            loop {
                let mut host = lock(&shared).unwrap();
                if host.screen_answered.contains_key("t") {
                    // A has released the Host lock. B arrives through the real setter.
                    let next = crate::screen_rules::explain(
                        crate::screen_rules::default_rules(),
                        "Which color?\n❯ 1. First\n  2. Second\nEnter to select · Esc to cancel",
                    );
                    assert!(next.waiting());

                    host.set_screen_wait("t", Some(next)).unwrap();
                    assert!(host.screen_waits["t"].waiting());
                    break;
                }
                drop(host);
                assert!(
                    Instant::now() < cutoff,
                    "fixture failed to reach index gate"
                );
                thread::yield_now();
            }
            worker
        })
        .join()
        .unwrap()
        .unwrap();
    let kept = lock(&shared)
        .unwrap()
        .screen_waits
        .get("t")
        .is_some_and(|q| q.waiting());

    drop((pause, shared));
    fs::remove_dir_all(root).unwrap();
    assert!(kept, "the old index callback cleared a newer screen wait");
}

#[test]
fn a_repaint_keeps_one_wait_but_a_return_to_work_ends_it() {
    let (mut host, root) = super::super::tests::fixture();
    host.workspace = fibo_core::sample::every_state();
    let id = "pty-running";
    let key =
        |host: &Host| host.snapshot().content["running"].event_key(fibo_core::hook::Event::Waiting);
    let say = |host: &mut Host, state: &str| {
        host.program_said(
            id,
            Some(Said {
                child_pending: false,
                state: state.into(),
                kind: None,
                progress: None,
                app: "claude".into(),
                title: String::new(),
                msg: String::new(),
            }),
        )
        .unwrap()
    };
    let ask = || {
        crate::screen_rules::explain(
            crate::screen_rules::default_rules(),
            "Which option?\n❯ 1. First\n  2. Second\nEnter to select · Esc to cancel",
        )
    };
    host.set_screen_wait(id, Some(ask())).unwrap();
    let first = key(&host);
    host.answer_screen_wait(id, Instant::now()).unwrap();
    host.set_screen_wait(id, Some(ask())).unwrap();
    assert_eq!(key(&host), first, "an arrow can repaint the same question");
    say(&mut host, "blocked");
    assert_eq!(
        key(&host),
        first,
        "a second source confirms the same question"
    );
    host.set_screen_wait(id, None).unwrap();
    say(&mut host, "working");
    say(&mut host, "blocked");
    let second = key(&host);
    assert_ne!(first, second);
    assert_eq!(second, key(&host));
    host.set_screen_wait(id, Some(ask())).unwrap();
    assert_eq!(second, key(&host));
    drop(host);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn an_earlier_input_cannot_answer_a_new_index_wait_in_memory_or_after_restart() {
    let (shared, root) = waiting_fixture();
    let mut host = lock(&shared).unwrap();
    let started = Instant::now();
    let answer = host.take_answer("t", started).unwrap().unwrap();
    let s = &answer.session;
    for signal in ["PostToolUse", "PermissionRequest"] {
        host.index
            .hook(
                s.runtime,
                &s.cli_session_id,
                &s.transcript,
                signal,
                &HookFacts::default(),
            )
            .unwrap();
    }
    let current = |index: &crate::log_index::Index| {
        index
            .card_for(s.runtime, &s.cli_session_id, &s.transcript)
            .unwrap()
            .unwrap()
    };
    let second = current(&host.index);
    assert!(second.waits_for_answer());
    assert_ne!(second.waiting_episode, answer.card.waiting_episode);
    assert!(!answer.record(&host.index).unwrap());
    host.index.flush().unwrap();
    let cold = crate::log_index::Index::open(&root, vec![(s.runtime, root.join("logs"))]).unwrap();
    assert!(!answer.record(&cold).unwrap());
    assert!(current(&cold).waits_for_answer());
    let mut next = host.workspace.clone();
    next.content.insert(s.id.clone(), Arc::new(second));
    host.commit(next).unwrap();
    host.answer_screen_wait("t", started).unwrap();
    assert!(
        current(&host.index).waits_for_answer(),
        "a write initiated before the new hook"
    );
    drop((cold, host));
    drop(shared);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_log_can_take_over_the_same_screen_event_until_the_wait_ends() {
    use fibo_core::hook::Event;
    let (mut host, root) = super::super::tests::fixture();
    host.workspace = fibo_core::sample::every_state();
    let id = "pty-running";
    let prompt = crate::screen_rules::explain(
        crate::screen_rules::default_rules(),
        "Which option?\n❯ 1. First\n  2. Second\nEnter to select · Esc to cancel",
    );
    host.set_screen_wait(id, Some(prompt.clone())).unwrap();
    let key = |host: &Host| host.snapshot().content["running"].event_key(Event::Waiting);
    let first = key(&host);
    let mut next = host.workspace.clone();
    let c = Arc::make_mut(next.content.get_mut("running").unwrap());
    c.turn = Turn::Waiting;
    c.begin_wait();
    host.commit(next).unwrap();
    assert_eq!(key(&host), first);
    host.set_screen_wait(id, None).unwrap();
    assert_eq!(key(&host), first, "still waiting on the log");
    let mut next = host.workspace.clone();
    Arc::make_mut(next.content.get_mut("running").unwrap()).turn = Turn::Running;
    host.commit(next).unwrap();
    host.set_screen_wait(id, Some(prompt)).unwrap();
    assert_ne!(key(&host), first);
    drop(host);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_new_screen_question_does_not_inherit_an_old_log_question_or_answer_it() {
    let (shared, root) = waiting_fixture();
    let mut host = lock(&shared).unwrap();
    let first = host.snapshot().content["live"].event_key(fibo_core::hook::Event::Waiting);
    let prompt = crate::screen_rules::explain(
        crate::screen_rules::default_rules(),
        "Which option?\n❯ 1. First\n  2. Second\nEnter to select · Esc to cancel",
    );
    host.set_screen_wait("t", Some(prompt)).unwrap();
    let next = host.snapshot();
    let second = &next.content["live"];
    assert_ne!(second.event_key(fibo_core::hook::Event::Waiting), first);
    assert!(second.waiting.contains("Which option"));
    host.answer_screen_wait("t", Instant::now()).unwrap();
    assert!(host.workspace.content["live"].waits_for_answer());
    drop(host);
    drop(shared);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn resumed_work_retires_the_log_wait_and_handoff_keeps_the_new_event() {
    use fibo_core::hook::Event;
    let (shared, root) = waiting_fixture();
    let mut host = lock(&shared).unwrap();
    let key = |host: &Host| host.snapshot().content["live"].event_key(Event::Waiting);
    let say = |host: &mut Host, state: &str| {
        host.program_said(
            "t",
            Some(Said {
                child_pending: false,
                state: state.into(),
                kind: None,
                progress: None,
                app: "claude".into(),
                title: String::new(),
                msg: String::new(),
            }),
        )
        .unwrap()
    };
    let first = key(&host);
    say(&mut host, "blocked");
    assert_eq!(first, key(&host));
    host.set_screen_wait("t", None).unwrap();
    say(&mut host, "working");
    say(&mut host, "blocked");
    let second = key(&host);
    assert_ne!(first, second);
    let handed = host.handoff_wait("t").unwrap();
    host.waits.clear();
    host.restore_wait("t", handed.clone());
    assert_eq!(second, key(&host));
    host.waits.clear();
    Arc::make_mut(host.workspace.content.get_mut("live").unwrap()).turn_key = "another turn".into();
    host.restore_wait("t", handed);
    assert!(host.waits.is_empty());
    drop(host);
    drop(shared);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_background_footer_appears_once_without_consuming_the_next_write_failure() {
    let (mut host, root) = super::super::tests::fixture();
    host.workspace.agent_sessions =
        vec![super::super::tests::session("s", 1, Some("t"), true).into()];
    host.workspace.content.insert(
        "s".into(),
        Arc::new(Content {
            turn: Turn::Completed,
            ..Default::default()
        }),
    );
    let before = host.workspace.revision;
    host.store.refuse_next_commit();
    let footer = "1 background terminal running · /ps to view · /stop to close";
    for _ in 0..2 {
        host.screen_background("t", footer).unwrap();
        assert_eq!(host.workspace.revision, before + 1);
        assert_eq!(host.snapshot().content["s"].background.unwrap().shells, 1);
        assert!(host.recognition.workspace_write_error.is_none());
    }
    assert!(host.commit(host.workspace.clone()).is_err());
    host.screen_background("t", "").unwrap();
    assert!(host.snapshot().content["s"].background.is_none());
    assert_eq!(host.workspace.revision, before + 2);
    assert!(host.recognition.workspace_write_error.is_some());
    drop(host);
    fs::remove_dir_all(root).unwrap();
}
