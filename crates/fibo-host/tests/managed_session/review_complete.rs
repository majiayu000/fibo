use super::*;
use fibo_core::{
    content::now,
    status::{can_complete_review, of, Status},
};
use std::io::Write;

pub(super) const SESSION: &str = "review-fixture";

pub(super) fn transcript(h: &Host) -> PathBuf {
    h.root.join("logs/codex/review.jsonl")
}

pub(super) fn append_turn(h: &Host, key: &str, finished: bool) {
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

fn pane(h: &Host, id: &str, dir: &str) {
    let codex = h.root.join("codex");
    let pid_file = h.root.join(format!("{id}.pid"));
    let script = format!(
        r#"echo $$ > {}; while read -r line; do case "$line" in
        replace) exec /bin/sleep 60 ;;
        slow) echo ready > {}; read -r next ;;
        park) set -m; /bin/sh -c {} ;;
        menu_job) set -m; /bin/sh -c {} ;;
        choose)
            stty -echo -icanon min 1
            printf '\033[2J\033[HWhich target?\n> 1. staging\n  2. production\nEnter to select · Esc to cancel\n'
            chosen=$(dd bs=1 count=1 2>/dev/null)
            stty echo icanon
            printf '\033[2J\033[Hchosen=[%s]\n' "$chosen" ;;
        block) printf '\033]7501;state=blocked:kind=question:app=review\007' ;;
        done|error) printf '\033]7501;state=%s:app=review\007' "$line" ;;
        clear) printf '\033]7501;state=clear:id=child\007' ;;
        child) printf '\033]7501;state=blocked:kind=question:id=child\007\033]7501;state=done:app=root\007' ;;
        *) break ;;
        esac; done"#,
        shell_quote(&pid_file.to_string_lossy()),
        shell_quote(&h.root.join("started").to_string_lossy()),
        shell_quote(&format!(
            "echo $$ > {}; exec /bin/sleep 10",
            shell_quote(&h.root.join("foreground.pid").to_string_lossy())
        )),
        shell_quote(&format!(
            r#"echo $$ > {}; stty -echo -icanon min 1
            printf '\033[2J\033[HWhich target?\n> 1. staging\n  2. production\nEnter to select · Esc to cancel\n'
            dd bs=1 count=1 2>/dev/null > {}"#,
            shell_quote(&h.root.join("foreground.pid").to_string_lossy()),
            shell_quote(&h.root.join("foreign-key").to_string_lossy())
        ))
    );
    let mut launch = h.launch(
        id,
        &format!(
            "exec {} -c {}",
            shell_quote(&codex.to_string_lossy()),
            shell_quote(&script)
        ),
    );
    let Request::Launch { cwd, .. } = &mut launch else {
        unreachable!()
    };
    *cwd = dir.into();
    h.call(launch).unwrap();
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
        cwd: dir.into(),
    })
    .unwrap();
}

pub(super) fn fixture() -> Host {
    let h = Host::start();
    h.setup();
    review_in(&h, "/tmp");
    h
}

fn review_in(h: &Host, dir: &str) {
    let log = transcript(h);
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    fs::write(
        &log,
        format!(
            "{}\n",
            serde_json::json!({
                "type": "session_meta",
                "payload": {"id":SESSION,"cwd":dir,"source":"cli","originator":"codex-tui"}
            })
        ),
    )
    .unwrap();
    append_turn(h, "one", true);
    std::os::unix::fs::symlink("/bin/sh", h.root.join("codex")).unwrap();
    pane(h, "first", dir);
    wait_for_turn(h, "first", "one", Status::Review);
}

pub(super) fn wait_for_turn(h: &Host, terminal: &str, turn: &str, status: Status) {
    wait_for(h, "expected review fixture turn and status", |w| {
        w.current_agent(terminal)
            .is_some_and(|s| w.current_turn(&s.id) == Some(turn) && of(w, s, now()) == status)
    });
}

fn completion(w: &Workspace, terminal: &str) -> Request {
    let session = w.current_agent(terminal).unwrap();
    Request::Edit {
        request: Some(RequestId::fresh()),
        edit: Edit::AcceptReview {
            id: session.id.clone(),
            seen: w.seen_session(session),
            version: w.session_outcome_version(&session.id).unwrap(),
            run: Some(w.agent_run(terminal).expect("verified review target")),
            input: w.review_input(&session.id),
        },
    }
}

/// Finishing a review releases the pane. It must not stand in for Git's merge
/// proof, a clean checkout or the last process leaving the directory.
#[test]
fn a_completed_session_worktree_is_listed_only_after_it_is_idle_merged_and_clean() {
    use serde_json::json;
    use std::path::Path;

    let h = Host::start();
    let root = h.root.canonicalize().unwrap();
    let repo = root.join("project");
    fs::create_dir(&repo).unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let out = fibo_core::git::command(dir)
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
    };
    git(&repo, &["init", "-qb", "main"]);
    let commit = ["commit", "--no-gpg-sign", "--allow-empty", "-qm", "turn"];
    git(&repo, &commit);
    let upstream = "refs/remotes/origin/main";
    git(&repo, &["update-ref", upstream, "HEAD"]);
    git(
        &repo,
        &["symbolic-ref", "refs/remotes/origin/HEAD", upstream],
    );
    let from = repo.to_str().unwrap().to_owned();
    h.call(Request::Edit {
        request: None,
        edit: Edit::AddSpace(Space {
            id: "s".into(),
            name: "Project".into(),
            cwd: from.clone(),
        }),
    })
    .unwrap();
    let Reply::Text(dir) = h
        .call(Request::NewWorktree {
            base: None,
            from,
            name: "Review".into(),
        })
        .unwrap()
    else {
        panic!("expected a checkout path")
    };
    let path = root.join("project.worktrees/review");
    assert_eq!(Path::new(&dir), path);
    review_in(&h, &dir);
    let scan = || {
        let Reply::ReclaimableWorktrees(rows) = h.call(Request::ScanWorktrees).unwrap() else {
            panic!("expected the worktree list")
        };
        serde_json::to_value(rows).unwrap()
    };
    assert_eq!(scan(), json!([]), "still in use");
    git(&path, &commit);
    let head = git(&path, &["rev-parse", "HEAD"]);
    let at: u64 = git(&path, &["log", "-1", "--format=%ct"]).parse().unwrap();
    let w = h.workspace();
    let session = w.current_agent("first").unwrap();
    assert_eq!((w.session_space(session), &session.cwd), (Some("s"), &dir));
    h.call(completion(&w, "first")).unwrap();
    wait_for(&h, "the reviewed terminal exits", |w| {
        !w.terminals
            .iter()
            .any(|t| t.id == "first" && t.state == ProcessState::Running)
    });
    let ended = h.workspace();
    assert_eq!(
        ended
            .agent_sessions
            .iter()
            .map(|s| (&s.id, &s.outcome))
            .collect::<Vec<_>>(),
        vec![(&session.id, &Outcome::Completed)]
    );
    assert_eq!(scan(), json!([]), "commit not yet merged");
    git(&repo, &["update-ref", upstream, &head]);
    let draft = path.join("draft");
    fs::write(&draft, "not committed").unwrap();
    assert_eq!(scan(), json!([]), "untracked file");
    fs::remove_file(draft).unwrap();
    let size = Command::new("/usr/bin/du")
        .arg("-skx")
        .arg(&path)
        .output()
        .unwrap();
    let kib: u64 = std::str::from_utf8(&size.stdout)
        .unwrap()
        .split_once('\t')
        .unwrap()
        .0
        .parse()
        .unwrap();
    assert_eq!(
        scan(),
        json!([{
            "path": dir, "head": head, "branch": "fibo/review", "committed_at": at,
            "target_bytes": null, "total_bytes": kib * 1024, "space": null, "can_remove": true
        }])
    );
}

pub(super) fn report(h: &Host, word: &str) {
    h.call(Request::SendText {
        session: None,
        id: "first".into(),
        text: word.into(),
        submit: true,
    })
    .unwrap();
}

#[test]
fn only_the_displayed_menu_can_receive_its_single_key() {
    let h = fixture();
    report(&h, "choose");
    let card = |w: &Workspace| {
        fibo_core::remote_cards::cards(w, &RecognitionStatus::default(), now())
            .into_iter()
            .find(|c| c.id == "first")
            .unwrap()
    };
    wait_for(&h, "a scoped choice", |w| card(w).wait_instance.is_some());
    let menu = card(&h.workspace());
    assert!(menu.waiting.as_deref().unwrap().contains("2. production"));
    let target = fibo_core::remote_cards::control_target(&menu).unwrap();
    let choice = |instance, key: &str| Request::WaitKey {
        id: "first".into(),
        target: target.clone(),
        instance,
        key: key.into(),
    };
    let instance = menu.wait_instance.unwrap();
    assert!(h.call(choice("previous".into(), "1")).is_err());
    assert!(h.call(choice(instance.clone(), "3")).is_err());
    let request = Request::Once {
        request: RequestId::fresh(),
        inner: Box::new(choice(instance.clone(), "2")),
    };
    h.call(request.clone()).unwrap();
    wait_for(&h, "the selected digit and no following Enter", |_| {
        matches!(h.call(Request::ReadScreen { id: "first".into(), rows: 24 }),
            Ok(Reply::Text(view)) if view.contains("chosen=[2]"))
    });
    h.call(request).unwrap();
    assert!(h.call(choice(instance, "1")).is_err());
    assert!(h.workspace().current_agent("first").is_some());
}

#[test]
fn a_different_foreground_job_cannot_receive_an_agents_menu_key() {
    let h = fixture();
    report(&h, "menu_job");
    let pid: u32 = wait_file(&h.root.join("foreground.pid"))
        .trim()
        .parse()
        .unwrap();
    let card = |w: &Workspace| {
        fibo_core::remote_cards::cards(w, &RecognitionStatus::default(), now())
            .into_iter()
            .find(|c| c.id == "first")
            .unwrap()
    };
    wait_for(&h, "the other job's menu", |w| {
        card(w).wait_instance.is_some()
    });
    assert!(fibo_platform::process::group_members(pid as i32).contains(&pid));
    let menu = card(&h.workspace());
    let key = Request::WaitKey {
        id: "first".into(),
        target: fibo_core::remote_cards::control_target(&menu).unwrap(),
        instance: menu.wait_instance.unwrap(),
        key: "2".into(),
    };
    assert!(h.call(key).is_err(), "sent an answer to the foreground job");
    assert_eq!(fs::metadata(h.root.join("foreign-key")).unwrap().len(), 0);
}

#[test]
fn a_live_prompt_vetoes_the_same_turn_and_only_a_new_request_can_retry() {
    let h = fixture();
    let original = h.workspace();
    let pending = completion(&original, "first");
    let id = &original.current_agent("first").unwrap().id;
    report(&h, "block");
    wait_for_turn(&h, "first", "one", Status::Waiting);
    let blocked = h.workspace();
    assert_eq!(
        original.session_outcome_version(id),
        blocked.session_outcome_version(id)
    );
    let refusal = h.call(pending.clone()).unwrap_err().to_string();
    assert!(h.workspace().terminal_tab("first").is_some());
    assert_eq!(
        h.workspace().current_agent("first").unwrap().outcome,
        Outcome::Open
    );

    // The pane still accepts input. Replaying the refusal must not close it even now.
    report(&h, "done");
    wait_for_turn(&h, "first", "one", Status::Review);
    assert_eq!(h.call(pending).unwrap_err().to_string(), refusal);
    let before = h.workspace();
    assert!(before.terminal_tab("first").is_some());
    h.call(completion(&before, "first")).unwrap();
    assert!(h.workspace().terminal_tab("first").is_none());
}

/// Only this decision's own receipt can authorize the delayed close.
fn mark(h: &Host) -> Edit {
    let w = h.workspace();
    let s = w.current_agent("first").unwrap();
    let seen = w.seen_session(s);
    let receipt = h
        .call(Request::DecideRunOutcome {
            run: w.agent_run("first").unwrap(),
            request: Some(RequestId::fresh()),
            version: w.session_outcome_version(&s.id).unwrap(),
            edit: Edit::SetOutcome {
                id: s.id.clone(),
                seen: Some(seen.clone()),
                outcome: Outcome::Completed,
            },
        })
        .unwrap();
    let Reply::OutcomeApplied {
        version: Some(version),
        current: Some(Outcome::Completed),
    } = receipt
    else {
        panic!("decision had no effect")
    };
    Edit::CloseCompleted {
        input: w.review_input(&s.id).unwrap(),
        run: w.agent_run("first").unwrap(),
        turn: seen.turn,
        failed_at: w.content.get(&s.id).and_then(|c| c.failed_at()),
        version,
    }
}

fn send_close(h: &Host, edit: Edit) -> io::Result<Reply> {
    h.call(Request::Edit {
        request: Some(RequestId::fresh()),
        edit,
    })
}

#[test]
fn a_live_decision_only_applies_to_the_execution_selected_before_queueing() {
    let h = fixture();
    let w = h.workspace();
    let s = w.current_agent("first").unwrap();
    let mut run = w.agent_run("first").unwrap();
    run.token = "previous-execution".into();
    let old = Request::DecideRunOutcome {
        request: Some(RequestId::fresh()),
        version: w.session_outcome_version(&s.id).unwrap(),
        edit: Edit::SetOutcome {
            id: s.id.clone(),
            seen: Some(w.seen_session(s)),
            outcome: Outcome::Completed,
        },
        run,
    };
    let error = h.call(old.clone()).unwrap_err().to_string();
    assert_eq!(
        h.workspace().current_agent("first").unwrap().outcome,
        s.outcome
    );
    let _ = mark(&h);
    assert_eq!(h.call(old).unwrap_err().to_string(), error);
}

#[test]
fn marking_an_idle_program_error_closes_its_pane() {
    let h = fixture();
    report(&h, "error");
    wait_for_turn(&h, "first", "one", Status::Error);
    send_close(&h, mark(&h)).unwrap();
    assert!(h.workspace().terminal_tab("first").is_none());
}

#[test]
fn an_animation_closes_the_confirmed_decision_only_once_even_though_it_displays_closed() {
    let h = fixture();
    let close = mark(&h);
    h.call(Request::SendInput {
        id: "first".into(),
        bytes: b"\x1b[O".to_vec(),
    })
    .unwrap();
    let w = h.workspace();
    let first = w.current_agent("first").unwrap();
    assert_eq!(of(&w, first, now()), Status::Closed);
    let request = Request::Edit {
        request: Some(RequestId::fresh()),
        edit: close,
    };
    h.call(request.clone()).unwrap();
    h.call(request).unwrap();
    let after = h.workspace();
    assert!(after.terminal_tab("first").is_none());
    assert_eq!(after.outcome_history.len(), w.outcome_history.len());
}

#[test]
fn input_after_the_review_card_was_shown_invalidates_that_card() {
    let h = fixture();
    let old = completion(&h.workspace(), "first");
    report(&h, "slow");
    assert_eq!(wait_file(&h.root.join("started")).trim(), "ready");
    assert!(
        h.call(old).is_err(),
        "a stale review closed after new input"
    );
    assert_eq!(
        h.workspace().current_agent("first").unwrap().outcome,
        Outcome::Open
    );
}

#[test]
fn typing_after_completion_keeps_the_pane_before_any_turn_evidence_arrives() {
    let h = fixture();
    let close = mark(&h);
    report(&h, "slow");
    assert_eq!(wait_file(&h.root.join("started")).trim(), "ready");
    assert!(
        send_close(&h, close).is_err(),
        "the old timer closed a CLI that accepted new input"
    );
    let w = h.workspace();
    assert_eq!(
        w.current_turn(&w.current_agent("first").unwrap().id),
        Some("one")
    );
    assert_eq!(
        w.current_agent("first").unwrap().outcome,
        Outcome::Completed
    );
    assert!(w.terminal_tab("first").is_some());
}

#[test]
fn a_new_prompt_after_marking_keeps_the_pane_and_the_decision() {
    let h = fixture();
    let close = mark(&h);
    report(&h, "block");
    wait_for_turn(&h, "first", "one", Status::Waiting);
    assert!(send_close(&h, close).is_err());
    let w = h.workspace();
    assert!(w.terminal_tab("first").is_some());
    assert_eq!(
        w.current_agent("first").unwrap().outcome,
        Outcome::Completed
    );
}

#[test]
fn a_later_completion_of_the_same_turn_cannot_authorize_the_original_timer() {
    let h = fixture();
    let close = mark(&h);
    let w = h.workspace();
    let s = w.current_agent("first").unwrap();
    h.call(Request::Edit {
        request: Some(RequestId::fresh()),
        edit: Edit::SetOutcome {
            id: s.id.clone(),
            seen: Some(w.seen_session(s)),
            outcome: Outcome::Open,
        },
    })
    .unwrap();
    let latest = mark(&h);
    assert!(send_close(&h, close).is_err());
    assert!(h.workspace().terminal_tab("first").is_some());
    append_turn(&h, "two", true);
    wait_for(&h, "the next turn", |w| {
        w.current_turn(&s.id) == Some("two")
    });
    assert!(send_close(&h, latest).is_err());
    assert!(h.workspace().terminal_tab("first").is_some());
}

#[test]
fn a_different_foreground_job_must_survive_the_agents_old_review() {
    let h = fixture();
    let before = h.workspace();
    let close = completion(&before, "first");
    let original = before.current_agent("first").unwrap();
    report(&h, "park");
    let pid: u32 = wait_file(&h.root.join("foreground.pid"))
        .trim()
        .parse()
        .unwrap();
    wait_for(&h, "an independent foreground group", |_| {
        fibo_platform::process::group_members(pid as i32).contains(&pid)
    });
    let result = h.call(close.clone());
    let after = h.workspace();
    assert!(
        result.is_err(),
        "review committed over another foreground job"
    );
    assert_eq!(
        after.current_agent("first").unwrap().outcome,
        original.outcome
    );
    assert!(after.terminal_tab("first").is_some());
    assert!(fibo_platform::process::exists(pid as i32));
    assert!(h.call(close).is_err());
}

#[test]
fn an_exec_can_replace_the_agent_without_changing_pid_or_birth() {
    let h = fixture();
    let w = h.workspace();
    let close = completion(&w, "first");
    let stop = Request::StopRun(w.agent_run("first").unwrap());
    let pid = wait_file(&h.root.join("first.pid")).trim().parse().unwrap();
    let birth = fibo_platform::inspect::started_micros(pid).unwrap();
    report(&h, "replace");
    wait_for(&h, "the process changed executable", |_| {
        fibo_platform::inspect::argv(pid)
            .is_ok_and(|args| args.first().is_some_and(|arg| arg.ends_with("sleep")))
    });
    assert_eq!(fibo_platform::inspect::started_micros(pid), Some(birth));
    assert!(h.call(stop).is_err());
    assert!(h.call(close).is_err());
    assert!(h.workspace().terminal_tab("first").is_some());
    assert_eq!(fibo_platform::inspect::started_micros(pid), Some(birth));
}

#[test]
fn a_previous_done_report_cannot_hide_the_next_running_turn_from_review() {
    let h = fixture();
    report(&h, "done");
    wait_for(&h, "completion report", |w| {
        w.content
            .get(&w.current_agent("first").unwrap().id)
            .is_some_and(|c| c.signal_detail.contains("done"))
    });
    append_turn(&h, "two", false);
    wait_for_turn(&h, "first", "two", Status::Review);
    let w = h.workspace();
    assert!(h.call(completion(&w, "first")).is_err());
    assert!(h.workspace().terminal_tab("first").is_some());
    assert_eq!(
        h.workspace().current_agent("first").unwrap().outcome,
        Outcome::Open
    );
    append_turn(&h, "three", true);
    wait_for_turn(&h, "first", "three", Status::Review);
    h.call(completion(&h.workspace(), "first")).unwrap();
}

#[test]
fn root_done_does_not_discard_a_childs_request_for_input() {
    let h = fixture();
    let request = completion(&h.workspace(), "first");
    report(&h, "child");
    wait_for(&h, "root completion report", |w| {
        w.content
            .get(&w.current_agent("first").unwrap().id)
            .is_some_and(|c| c.signal_detail.contains("done"))
    });
    let w = h.workspace();
    let s = w.current_agent("first").unwrap();
    assert_eq!(of(&w, s, now()), Status::Review);
    assert!(!can_complete_review(&w, s, now()));
    assert!(h.call(request).is_err());
    assert!(h.workspace().terminal_tab("first").is_some());
    report(&h, "clear");
    wait_for(&h, "only the hidden child changed", |w| {
        w.current_agent("first")
            .is_some_and(|s| can_complete_review(w, s, now()))
    });
    let fresh = completion(&h.workspace(), "first");
    h.call(Request::Edit {
        request: None,
        edit: Edit::RenameSession {
            id: s.id.clone(),
            name: "Renamed".into(),
        },
    })
    .unwrap();
    h.call(fresh).unwrap();
    let w = h.workspace();
    assert!(w.terminal_tab("first").is_none());
    assert!(w
        .agent_sessions
        .iter()
        .any(|e| e.id == s.id && e.name == "Renamed"));
}

#[test]
fn review_from_a_different_execution_or_an_old_window_keeps_the_original_pane() {
    let h = fixture();
    let w = h.workspace();
    let mut old = completion(&w, "first");
    let Request::Edit {
        edit:
            Edit::AcceptReview {
                id,
                seen,
                version,
                run: Some(run),
                ..
            },
        ..
    } = &mut old
    else {
        unreachable!()
    };
    let prior = serde_json::json!({"CompleteReview":{"id":id, "seen":seen, "version":version,"terminal":"first"}});
    run.token = "previous-execution".into();
    let unprotected = Request::Edit {
        request: Some(RequestId::fresh()),
        edit: serde_json::from_value(prior).unwrap(),
    };
    assert!(h.call(old).is_err());
    assert!(h.call(unprotected).is_err());
    assert!(h.workspace().terminal_tab("first").is_some());
    h.call(completion(&w, "first")).unwrap();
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
    pane(&h, "second", "/tmp");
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
