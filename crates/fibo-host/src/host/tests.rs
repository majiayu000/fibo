use super::*;
pub(super) fn fixture() -> (Host, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!("kl-snapshot-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let (store, _) = Store::open(&root).unwrap();
    let index = crate::log_index::Index::open(&root, vec![]).unwrap();
    (test_host(&root, store, Workspace::default(), index), root)
}

pub(super) fn test_host(
    root: &Path,
    store: Store,
    workspace: Workspace,
    index: crate::log_index::Index,
) -> Host {
    let transcripts = Arc::new(Mutex::new(index.fork(root).unwrap()));
    Host {
        transcripts,
        store,
        workspace,
        terminals: HashMap::new(),
        terminal_tokens: HashMap::new(),
        closed: Default::default(),
        launch: None,
        instance: "test".into(),
        index,
        recognition: RecognitionStatus::default(),
        log_events: None,
        new_roots: None,
        recognition_subscribers: HashMap::new(),
        event_subscribers: HashMap::new(),
        events: Default::default(),
        status_log: Default::default(),
        exits: None,
        terminal_pids: HashMap::new(),
        agent_pids: HashMap::new(),
        unbound_pids: HashMap::new(),
        released_logs: Default::default(),
        unrecorded_pids: HashMap::new(),
        submits: HashMap::new(),
        input_probes: Default::default(),
        started_clis: HashMap::new(),
        deadlines: None,
        pending_terminal_exits: Default::default(),
        pending_agent_exits: Default::default(),
        myself: std::sync::Weak::new(),
        http_asks: HashMap::new(),
        screen_waits: HashMap::new(),
        screen_answered: HashMap::new(),
        waits: HashMap::new(),
        title_busy: HashMap::new(),
        screen_busy: HashMap::new(),
        hooks: Default::default(),
        report_back: Default::default(),
        shell_watch: Default::default(),
        scheduler: Default::default(),
        keeper: Default::default(),
        reconciled: HashMap::new(),
        remote: None,
    }
}
pub(super) fn session(
    id: &str,
    updated: u64,
    terminal: Option<&str>,
    current: bool,
) -> AgentSession {
    AgentSession {
        id: id.into(),
        runtime: Agent::Codex,
        cli_session_id: id.into(),
        terminal: terminal.map(str::to_owned),
        current,
        task: None,
        outcome: Outcome::Open,
        updated,
        cwd: "/tmp".into(),
        transcript: String::new(),
        name: String::new(),
        binding: None,
    }
}
#[test]
fn two_windows_settings_keep_the_other_change_after_restart() {
    let (host, root) = fixture();
    let a = host.workspace.settings.clone();
    let b = a.clone();
    let shared = Arc::new(Mutex::new(host));
    for change in [
        Setting::Notifications {
            seen: a.notifications,
            value: true,
        },
        Setting::Sound {
            seen: b.sound,
            value: true,
        },
    ] {
        let edit = Edit::SetSetting(change);
        let wire = serde_json::to_value(&edit).unwrap();
        assert!(
            wire.get("Settings").is_none(),
            "a legacy Host must not apply a full write"
        );
        let reply = client::dispatch(
            &shared,
            Request::Edit {
                edit: serde_json::from_value(wire).unwrap(),
                request: Some(RequestId::fresh()),
            },
        )
        .unwrap();
        assert!(matches!(reply, Reply::Workspace(_)));
    }
    let expected = Settings {
        notifications: true,
        sound: true,
        ..a
    };
    assert_eq!(lock(&shared).unwrap().workspace.settings, expected);
    drop(shared);
    let (store, loaded) = Store::open(&root).unwrap();
    assert_eq!(loaded.settings, expected);
    drop(store);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn settings_reject_a_conflicting_choice_and_legacy_full_write() {
    let (host, root) = fixture();
    let shared = Arc::new(Mutex::new(host));
    let save = |edit, request| {
        client::dispatch(
            &shared,
            Request::Edit {
                edit,
                request: Some(request),
            },
        )
    };
    let days = |seen, value| Edit::SetSetting(Setting::StaleDays { seen, value });
    save(days(3, 7), RequestId::fresh()).unwrap();
    // The same choice by another window is harmless.
    save(days(3, 7), RequestId::fresh()).unwrap();
    let request = RequestId::fresh();
    let conflict = save(days(3, 14), request.clone()).unwrap_err();
    assert_eq!(
        conflict.to_string(),
        t!("这项设置刚被改过，请核对最新值后再选")
    );
    let old: Edit = serde_json::from_value(serde_json::json!({
        "Settings": { "stale_days": 3, "away_minutes": 15,
                      "notifications": false, "default_agent": Agent::default() }
    }))
    .unwrap();
    let legacy = save(old, RequestId::fresh()).unwrap_err();
    assert_eq!(
        legacy.to_string(),
        t!("请更新 Fibo 后再改设置，现有设置已保留")
    );
    assert_eq!(lock(&shared).unwrap().workspace.settings.stale_days, 7);
    save(days(7, 3), RequestId::fresh()).unwrap();
    // A retry must return the original refusal even after someone restores the old value.
    assert_eq!(
        save(days(3, 14), request).unwrap_err().to_string(),
        conflict.to_string()
    );
    assert_eq!(
        lock(&shared).unwrap().workspace.settings,
        Settings::default()
    );
    drop(shared);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn space_edits_merge_across_windows_and_a_retry_cannot_undo_a_later_rename() {
    let (host, root) = fixture();
    let shared = Arc::new(Mutex::new(host));
    let save = |edit, request| {
        client::dispatch(
            &shared,
            Request::Edit {
                edit,
                request: Some(request),
            },
        )
    };
    let original = Space {
        id: "s".into(),
        name: "before".into(),
        cwd: "/old".into(),
    };
    save(Edit::AddSpace(original.clone()), RequestId::fresh()).unwrap();
    let rename = |seen: &str, name: &str| Edit::RenameSpace {
        id: original.id.clone(),
        seen: seen.into(),
        name: name.into(),
    };
    let request = RequestId::fresh();
    let first = rename(&original.name, "first");
    save(first.clone(), request.clone()).unwrap();
    save(
        Edit::SetSpaceDir {
            id: original.id.clone(),
            seen: original.cwd.clone(),
            cwd: "/picked".into(),
        },
        RequestId::fresh(),
    )
    .unwrap();
    save(rename("first", "latest"), RequestId::fresh()).unwrap();
    // The original receipt still succeeds. A new request with the same stale
    // arguments must fail, and the original id cannot authorize changed input.
    save(first.clone(), request.clone()).unwrap();
    assert!(save(first, RequestId::fresh()).is_err());
    assert!(save(rename("latest", "first"), request).is_err());
    drop(shared);
    let (store, loaded) = Store::open(&root).unwrap();
    assert_eq!(loaded.spaces[0].name, "latest");
    assert_eq!(loaded.spaces[0].cwd, "/picked");
    drop(store);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_workspace_write_error_stays_visible_until_a_commit_succeeds() {
    let (mut host, root) = fixture();
    let revision = host.workspace.revision;
    let mut next = host.workspace.clone();
    next.edit(Edit::AddSpace(Space {
        id: "health-fixture".into(),
        name: "Health".into(),
        cwd: "/tmp".into(),
    }))
    .unwrap();
    host.store.refuse_next_commit();
    let error = host.commit(next.clone()).unwrap_err();
    let status = recognition_status(&host);
    assert_eq!(status.workspace_revision, revision);
    assert_eq!(status.workspace_write_error, Some(error.to_string()));
    assert!(host.workspace.spaces.is_empty());

    host.store.refuse_next_commit();
    assert!(host.commit(next.clone()).is_err());
    assert!(recognition_status(&host).workspace_write_error.is_some());
    host.commit(next).unwrap();
    let status = recognition_status(&host);
    assert_eq!(status.workspace_revision, revision + 1);
    assert!(status.workspace_write_error.is_none());
    assert_eq!(host.workspace.spaces[0].id, "health-fixture");
    drop(host);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn snapshot_keeps_only_retained_content_and_applies_screen_wait_without_mutating_source() {
    use fibo_core::content::{Content, Turn};
    let (mut host, root) = fixture();
    host.workspace.agent_sessions = vec![
        session("recent-no-content", fibo_core::content::now(), None, false).into(),
        session("expired", 0, None, false).into(),
        session("live", 0, Some("t"), true).into(),
        session("historical", 0, Some("history"), false).into(),
    ];
    for id in ["expired", "live", "historical", "orphan"] {
        host.workspace
            .content
            .insert(id.into(), std::sync::Arc::new(Content::default()));
    }
    let seen = crate::screen_rules::explain(
        crate::screen_rules::bundled(Agent::Claude),
        "Do you want to continue?\n❯ 1. Yes\n  2. No",
    );
    host.title_busy
        .insert("t".into(), BusyCue::new("live", 1, None));
    assert!(seen.waiting());
    host.screen_waits.insert("t".into(), seen);
    let snapshot = host.snapshot();
    assert_eq!(
        snapshot
            .agent_sessions
            .iter()
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>(),
        ["recent-no-content", "live", "historical"]
    );
    let mut ids = snapshot
        .content
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>();
    ids.sort();
    assert_eq!(ids, ["historical", "live"]);
    let live = &snapshot.content["live"];
    assert_eq!(live.turn, Turn::Waiting);
    assert_eq!(live.waiting_episode, 1);
    assert_eq!(live.approval, "Do you want to continue?");
    assert_eq!(live.signal, "画面");
    assert_eq!(
        snapshot.content["historical"],
        std::sync::Arc::new(Content::default())
    );
    assert_eq!(host.workspace.agent_sessions.len(), 4);
    assert_eq!(
        host.workspace.content["live"],
        std::sync::Arc::new(Content::default())
    );
    host.workspace.agent_sessions.clear();
    assert!(host.snapshot().content.is_empty());
    drop(host);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn an_ended_turn_outlasts_its_old_busy_cues() {
    use fibo_core::content::{Content, Turn};
    let (mut host, root) = fixture();
    host.workspace.agent_sessions = vec![session("live", 0, Some("t"), true).into()];
    for turn in [Turn::Interrupted, Turn::Completed] {
        let ended = Content {
            turn,
            turn_started: 99,
            turn_key: "first".into(),
            signal_at: 100,
            ..Content::default()
        };
        host.title_busy
            .insert("t".into(), BusyCue::new("live", 99, None));
        host.screen_busy
            .insert("t".into(), BusyCue::new("live", 100, None));
        host.workspace
            .content
            .insert("live".into(), std::sync::Arc::new(ended));
        assert_eq!(host.snapshot().content["live"].turn, turn);

        // A new cue after the end can start another turn within the very same second.
        let cue = BusyCue::new("live", 100, Some(&host.workspace.content["live"]));
        host.screen_busy.insert("t".into(), cue);
        let live = &host.snapshot().content["live"];
        assert_eq!(live.turn, Turn::Running);
        assert_eq!(live.turn_started, 100);

        // If another turn also ended in that second, the cue preceded that ending.
        let content = host.workspace.content.get_mut("live").unwrap();
        std::sync::Arc::make_mut(content).turn_key = "second".into();
        assert_eq!(host.snapshot().content["live"].turn, turn);
    }
    drop(host);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn idle_and_a_spinner_cannot_interrupt_a_completed_turn() {
    use fibo_core::content::{Content, Turn};
    let (mut host, root) = fixture();
    host.workspace.agent_sessions = vec![session("live", 0, Some("t"), true).into()];
    let ended = Content {
        turn: Turn::Completed,
        signal: "日志".into(),
        signal_at: 100,
        turn_started: 90,
        turn_key: "first".into(),
        ..Content::default()
    };
    host.workspace
        .content
        .insert("live".into(), Arc::new(ended));
    let idle = crate::program_status::Said {
        child_pending: false,
        state: "idle".into(),
        app: "codex".into(),
        kind: None,
        progress: None,
        title: String::new(),
        msg: String::new(),
    };
    host.program_said("t", Some(idle)).unwrap();
    for title in [true, false] {
        if title {
            host.title_changed("t", "⠋ proj").unwrap();
            assert!(host.title_busy.contains_key("t"));
        } else {
            host.screen_busy("t", "• Working (3s • esc to interrupt)")
                .unwrap();
            assert!(host.screen_busy.contains_key("t"));
        }
        let live = &host.current_snapshot().content["live"];
        assert_eq!(live.turn, Turn::Completed);
        assert_eq!(live.signal_at, 100);
        assert!(
            live.live_pending,
            "a live cue still blocks automatic closure"
        );
        host.title_changed("t", "proj").unwrap();
        host.screen_busy("t", "").unwrap();
        assert!(!host.snapshot().content["live"].live_pending);
    }
    // A turn that really began in the transcript can still be interrupted.
    Arc::make_mut(host.workspace.content.get_mut("live").unwrap()).turn = Turn::Running;
    assert_eq!(host.snapshot().content["live"].turn, Turn::Interrupted);
    drop(host);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn an_approved_dialog_runs_again_once_the_screen_ticks() {
    use fibo_core::content::{Content, Turn};
    let (mut host, root) = fixture();
    host.workspace.agent_sessions = vec![session("live", 0, Some("t"), true).into()];
    let asked = Content {
        turn: Turn::Waiting,
        waiting: "CLI 请求工具审批（Hook）".into(),
        signal: "Hook".into(),
        signal_at: 100,
        ..Content::default()
    };
    host.workspace
        .content
        .insert("live".into(), std::sync::Arc::new(asked));
    // Still on screen: waiting, even with a timer line under the dialog.
    let seen = crate::screen_rules::explain(
        crate::screen_rules::bundled(Agent::Claude),
        "Do you want to proceed?\n❯ 1. Yes\n  2. No",
    );
    host.screen_waits.insert("t".into(), seen);
    host.screen_busy
        .insert("t".into(), BusyCue::new("live", 101, None));
    assert_eq!(host.snapshot().content["live"].turn, Turn::Waiting);
    // Answered: the dialog is gone and the timer came back after it.
    host.screen_waits.remove("t");
    let live = &host.snapshot().content["live"];
    assert_eq!(live.turn, Turn::Running);
    assert!(live.waiting.is_empty());
    // The title can already have been spinning before this prompt appeared.
    host.title_busy
        .insert("t".into(), BusyCue::new("live", 99, None));
    let live = &host.snapshot().content["live"];
    assert_eq!(live.turn, Turn::Running);
    assert_eq!(live.signal_at, 101);
    // A timer from before the dialog proves nothing about it.
    host.screen_busy
        .insert("t".into(), BusyCue::new("live", 99, None));
    assert_eq!(host.snapshot().content["live"].turn, Turn::Waiting);
    drop(host);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn a_program_report_outranks_screen_guesses_and_ends_with_its_program() {
    use crate::program_status::Said;
    use fibo_core::content::{Content, Turn};
    let (mut host, root) = fixture();
    host.workspace.agent_sessions = vec![session("live", 0, Some("t"), true).into()];
    host.workspace
        .content
        .insert("live".into(), std::sync::Arc::new(Content::default()));
    // The title spins, but the program says it is waiting on the user.
    host.title_busy
        .insert("t".into(), BusyCue::new("live", 1, None));
    let said = |state: &str, msg: &str| Said {
        child_pending: false,
        state: state.into(),
        kind: None,
        progress: None,
        app: "my-script".into(),
        title: String::new(),
        msg: msg.into(),
    };
    host.program_said("t", Some(said("blocked", "要部署到生产吗？")))
        .unwrap();
    let live = &host.snapshot().content["live"];
    assert_eq!(live.turn, Turn::Waiting);
    assert_eq!(live.waiting, "要部署到生产吗？（程序上报）");
    assert_eq!(live.signal, "程序上报");
    // The same word again keeps its time; a new word restarts it.
    let since = host.recognition.terminal_reports["t"].since;
    host.recognition
        .terminal_reports
        .get_mut("t")
        .unwrap()
        .since = 7;
    host.program_said("t", Some(said("blocked", "还在等")))
        .unwrap();
    assert_eq!(host.recognition.terminal_reports["t"].since, 7);
    host.program_said("t", Some(said("done", ""))).unwrap();
    assert!(host.recognition.terminal_reports["t"].since >= since);
    assert_eq!(host.snapshot().content["live"].turn, Turn::Completed);
    // Its command ended: back to what the title and the log say.
    host.program_said("t", None).unwrap();
    assert!(host.recognition.terminal_reports.is_empty());
    assert_eq!(host.snapshot().content["live"].signal, "标题");
    drop(host);
    fs::remove_dir_all(root).unwrap();
}

/// Stage 4: `/new` in a terminal puts another conversation there; subscribers hear
/// `session_switched` naming the new one and, as `detail`, the one before, once.
#[test]
fn a_terminal_that_moves_to_another_conversation_says_so_once() {
    let mut w = Workspace::default();
    w.terminals.push(Terminal {
        id: "t".into(),
        space: "s".into(),
        argv: vec![],
        cwd: "/tmp".into(),
        pid: Some(1),
        state: ProcessState::Running,
        exit_code: None,
        error: None,
    });
    w.agent_sessions = vec![session("old", 0, Some("t"), true).into()];
    let mut tracker = events::Tracker::default();
    tracker.seed(&w);
    let switched = |n: &Vec<fibo_core::hook::Notice>| {
        n.iter()
            .filter(|n| n.event == "session_switched")
            .map(|n| (n.session.clone(), n.detail.clone(), n.terminal.clone()))
            .collect::<Vec<_>>()
    };
    assert!(switched(&tracker.changes(&w)).is_empty());
    w.agent_sessions[0].current = false;
    w.agent_sessions
        .push(session("new", 1, Some("t"), true).into());
    assert_eq!(
        switched(&tracker.changes(&w)),
        [("new".into(), "old".into(), Some("t".into()))]
    );
    assert!(switched(&tracker.changes(&w)).is_empty(), "said once");
}

#[test]
fn a_permission_wait_reaches_the_first_banner_without_enabling_terminal_answers() {
    use crate::screen_rules::{explain, Rules, Source};
    use fibo_core::content::Turn;
    use serde_json::json;

    let (mut host, root) = fixture();
    host.workspace = fibo_core::sample::every_state();
    host.workspace.settings.notifications = true;
    let mut waiting = Content {
        interactive: true,
        turn: Turn::Waiting,
        turn_key: "turn".into(),
        turn_started: 7,
        waiting_episode: 1,
        waiting: "Permission required".into(),
        ..Default::default()
    };
    host.workspace
        .content
        .insert("waiting".into(), Arc::new(waiting.clone()));
    let declaration: serde_json::Value =
        serde_json::from_str(include_str!("../../../../plugins/opencode/agent.json")).unwrap();
    let rules =
        Arc::new(Rules::parse(&declaration["screen_rules"].to_string(), Source::Bundled).unwrap());
    for buttons in [
        "Allow once   Allow always   Reject",
        "Allow once   Always allow   Reject",
    ] {
        let tail = format!("┃  △ Permission required\n┃  → Read src/main.rs\n┃  {buttons}\n");
        host.screen_waits
            .insert("pty-waiting".into(), explain(rules.clone(), &tail));
        let expected = Content {
            permission_prompt: true,
            live_pending: true,
            ..waiting.clone()
        };
        let snapshot = host.snapshot();
        assert_eq!(snapshot.content["waiting"].as_ref(), &expected);
        assert_eq!(host.workspace.content["waiting"].as_ref(), &waiting);

        let mut old = serde_json::to_value(&expected).unwrap();
        assert_eq!(
            old.as_object_mut().unwrap().remove("permission_prompt"),
            Some(json!(true))
        );
        assert_eq!(
            old.as_object_mut().unwrap().remove("live_pending"),
            Some(json!(true))
        );
        assert_eq!(serde_json::from_value::<Content>(old).unwrap(), waiting);
    }

    let shared = Arc::new(Mutex::new(host));
    let claim = Request::ClaimNotification {
        session: "waiting".into(),
        key: "waiting:turn:7:1".into(),
        desktop: None,
        approval: true,
    };
    // No authenticated provider. The first claim can open, the next is a duplicate.
    for expected in [true, false] {
        let reply = client::dispatch(&shared, claim.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(reply).unwrap(),
            json!({"NotificationClaimed":expected})
        );
    }
    // Two routes to the same desktop share a receipt. Another desktop gets its own.
    for (desktop, expected) in [("desk", true), ("desk", false), ("laptop", true)] {
        assert_eq!(
            notification_claimed(&shared, "waiting", "waiting:turn:7:1", Some(desktop)),
            expected
        );
    }
    waiting.begin_wait();
    lock(&shared)
        .unwrap()
        .workspace
        .content
        .insert("waiting".into(), Arc::new(waiting.clone()));
    for (sound, expected) in [(false, false), (true, true), (true, false)] {
        {
            let mut host = lock(&shared).unwrap();
            host.workspace.settings.notifications = false;
            host.workspace.settings.sound = sound;
        }
        assert_eq!(
            notification_claimed(&shared, "waiting", "waiting:turn:7:2", None),
            expected
        );
    }
    let mut host = lock(&shared).unwrap();
    let question = explain(
        crate::screen_rules::default_rules(),
        "Which option?\n❯ 1. First\n  2. Second\nEnter to select · Esc to cancel",
    );
    assert_eq!(question.question(), Some("Which option?"));
    host.screen_waits.insert("pty-waiting".into(), question);
    assert_eq!(
        host.snapshot().content["waiting"].as_ref(),
        &Content {
            live_pending: true,
            waiting: "Which option?".into(),
            choices: vec!["First".into(), "Second".into()],
            ..waiting
        }
    );
    drop(host);
    drop(shared);
    fs::remove_dir_all(root).unwrap();
}

fn notification_claimed(shared: &Shared, session: &str, key: &str, desktop: Option<&str>) -> bool {
    let request = Request::ClaimNotification {
        desktop: desktop.map(str::to_owned),
        session: session.into(),
        key: key.into(),
        approval: false,
    };
    let Reply::NotificationClaimed(claimed) = client::dispatch(shared, request).unwrap() else {
        panic!("unexpected notification reply");
    };
    claimed
}

#[test]
fn waits_are_unique_after_a_screen_only_answer() {
    use fibo_core::hook::Event;
    let (mut host, root) = fixture();
    host.workspace = fibo_core::sample::every_state();
    host.workspace.settings.notifications = true;
    let shared = Arc::new(Mutex::new(host));
    let ask = |topic: &str| {
        let question = crate::screen_rules::explain(
            crate::screen_rules::default_rules(),
            &format!("{topic}?\n❯ 1. First\n  2. Second\nEnter to select · Esc to cancel"),
        );
        assert!(question.waiting());
        let mut host = lock(&shared).unwrap();
        host.set_screen_wait("pty-running", Some(question)).unwrap();
        let snap = host.snapshot();
        assert_eq!(
            snap.content["running"].turn,
            fibo_core::content::Turn::Waiting
        );
        snap.content["running"].event_key(Event::Waiting)
    };
    let claim = |key: &str| {
        [None, Some("desk")].map(|desktop| notification_claimed(&shared, "running", key, desktop))
    };
    let a = ask("Which option");
    assert_eq!(claim(&a), [true; 2]);
    overlay::answer_screen_wait(&shared, "pty-running", Instant::now()).unwrap();
    assert_eq!(
        lock(&shared).unwrap().snapshot().content["running"].turn,
        fibo_core::content::Turn::Running
    );
    let b = ask("Which color");
    assert_ne!(a, b);
    assert_eq!(claim(&b), [true; 2]);
    let results = [claim(&a), claim(&b)];
    drop(shared);
    fs::remove_dir_all(root).unwrap();
    assert_eq!(
        results, [[false; 2]; 2],
        "a late A must not replace B's receipt"
    );
}

#[test]
fn notification_claims_follow_current_attention_and_sound_settings() {
    use fibo_core::hook::Event;
    let (mut host, root) = fixture();
    host.workspace = fibo_core::sample::every_state();
    host.workspace.settings.sound = true;
    host.workspace.settings.notifications = false;
    let shared = Arc::new(Mutex::new(host));
    let claim = |session: &str, event| {
        let key = lock(&shared).unwrap().snapshot().content[session].event_key(event);
        notification_claimed(&shared, session, &key, Some("desk"))
    };
    assert!(!claim("review", Event::Done));
    assert!(claim("error", Event::Error));
    lock(&shared).unwrap().workspace.settings.notifications = true;
    assert!(claim("review", Event::Done));
    for id in ["hidden", "deferred", "running"] {
        assert!(!claim(id, Event::Waiting), "{id} has no waiting banner");
    }
    lock(&shared)
        .unwrap()
        .workspace
        .quiet_spaces
        .insert("space".into());
    assert!(!claim("waiting", Event::Waiting));
    drop(shared);
    fs::remove_dir_all(root).unwrap();
}
