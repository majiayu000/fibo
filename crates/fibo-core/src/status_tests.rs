use super::*;
use crate::content::Background;
use crate::model::Agent;

const NOW: u64 = 10 * 86400;

fn session(terminal: Option<&str>, current: bool) -> AgentSession {
    AgentSession {
        id: "s".into(),
        runtime: Agent::Codex,
        cli_session_id: "c".into(),
        terminal: terminal.map(Into::into),
        current,
        task: None,
        outcome: Outcome::Open,
        updated: NOW,
        cwd: "/tmp".into(),
        transcript: "f".into(),
        binding: None,
        name: String::new(),
    }
}
fn content(turn: Turn) -> Content {
    Content {
        updated: NOW,
        turn_started: NOW,
        turn,
        asks: vec![crate::content::Quote::default()],
        ..Default::default()
    }
}
/// A workspace whose terminal `t` runs, or has exited with `exit`.
fn workspace(c: Option<Content>, exit: Option<i32>) -> Workspace {
    let mut w = Workspace::default();
    w.terminals.push(Terminal {
        id: "t".into(),
        space: String::new(),
        argv: vec![],
        cwd: "/tmp".into(),
        pid: None,
        state: if exit.is_some() {
            ProcessState::Exited
        } else {
            ProcessState::Running
        },
        exit_code: exit,
        error: None,
    });
    if let Some(c) = c {
        w.content.insert("s".into(), std::sync::Arc::new(c));
    }
    w
}
fn live_status(c: Option<Content>) -> Status {
    of(&workspace(c, None), &session(Some("t"), true), NOW)
}
fn recorded_status(c: Option<Content>) -> Status {
    of(&workspace(c, Some(0)), &session(Some("t"), false), NOW)
}

#[test]
fn live_agent_reads_what_it_does_now() {
    assert_eq!(live_status(Some(content(Turn::Waiting))), Status::Waiting);
    assert_eq!(live_status(Some(content(Turn::Running))), Status::Running);
    assert_eq!(live_status(None), Status::Fresh);
    assert_eq!(live_status(Some(content(Turn::Error))), Status::Error);
    assert_eq!(
        live_status(Some(content(Turn::Interrupted))),
        Status::Paused
    );
    assert_eq!(live_status(Some(content(Turn::Completed))), Status::Review);
    let with = |b: Background| {
        let mut c = content(Turn::Completed);
        c.background = Some(b);
        live_status(Some(c))
    };
    assert_eq!(
        with(Background {
            agents: 1,
            ..Default::default()
        }),
        Status::Running
    );
    assert_eq!(
        with(Background {
            shells: 1,
            ..Default::default()
        }),
        Status::Review,
        "a server wakes nothing: the turn is over"
    );
    assert_eq!(
        with(Background {
            crons: 1,
            ..Default::default()
        }),
        Status::Background
    );
    // Of three shells, one a job it waits for (a test run): the turn is not over.
    // Only servers left (an http.server, a relay): it is, and nothing is being waited on.
    assert_eq!(
        with(Background {
            shells: 3,
            jobs: 1,
            ..Default::default()
        }),
        Status::Running
    );
    assert_eq!(
        with(Background {
            shells: 3,
            jobs: 0,
            ..Default::default()
        }),
        Status::Review
    );
}

#[test]
fn your_decision_overrides_an_ended_turn_but_not_a_running_one() {
    let mut w = workspace(Some(content(Turn::Completed)), None);
    let mut s = session(Some("t"), true);
    s.outcome = Outcome::Completed;
    assert_eq!(of(&w, &s, NOW), Status::Closed);
    s.outcome = Outcome::Deferred {
        reason: String::new(),
        until: NOW + 1,
    };
    assert_eq!(of(&w, &s, NOW), Status::Deferred);
    assert_eq!(of(&w, &s, NOW + 1), Status::Review);
    w.content
        .get_mut("s")
        .map(std::sync::Arc::make_mut)
        .unwrap()
        .turn = Turn::Running;
    s.outcome = Outcome::Completed;
    assert_eq!(of(&w, &s, NOW), Status::Running);
    s.outcome = Outcome::Abandoned;
    for (turn, label) in [
        (Turn::Running, Status::Running.label()),
        (Turn::Waiting, Status::Waiting.label()),
        (Turn::Completed, crate::t!("已放弃")),
    ] {
        std::sync::Arc::make_mut(w.content.get_mut("s").unwrap()).turn = turn;
        assert_eq!(s.outcome.session_status_label(of(&w, &s, NOW)), label);
    }
}

#[test]
fn recorded_session_reads_its_log() {
    // An agent outside Fibo: its log is all there is.
    assert_eq!(
        of(
            &workspace(Some(content(Turn::Waiting)), Some(0)),
            &session(None, false),
            NOW
        ),
        Status::Waiting
    );
    // Its Fibo terminal has ended: nobody is left to answer.
    assert_eq!(
        recorded_status(Some(content(Turn::Waiting))),
        Status::Paused
    );
    assert_eq!(
        recorded_status(Some(content(Turn::Completed))),
        Status::Review
    );
    assert_eq!(
        recorded_status(Some(content(Turn::Interrupted))),
        Status::Paused
    );
    assert_eq!(recorded_status(Some(content(Turn::Error))), Status::Error);
    // Exited non-zero: failed whatever the log said last.
    let w = workspace(Some(content(Turn::Completed)), Some(1));
    assert_eq!(of(&w, &session(Some("t"), false), NOW), Status::Error);
    // A log still running within 15 minutes is running; past the stale days, stale.
    let s = session(None, false);
    let w = workspace(Some(content(Turn::Running)), None);
    assert_eq!(of(&w, &s, NOW + 60), Status::Running);
    assert_eq!(of(&w, &s, NOW + 4 * 86400), Status::Stale);
}

#[test]
fn every_status_has_its_own_key_word_and_glyph() {
    for (i, a) in Status::ALL.iter().enumerate() {
        for b in &Status::ALL[i + 1..] {
            assert_ne!(a.key(), b.key());
            assert_ne!(a.label(), b.label());
            assert_ne!(a.glyph(), b.glyph());
        }
    }
}

/// orca#10633: the agent quit at a permission prompt and its Fibo terminal is
/// back at the shell, or the terminal itself is gone. Nobody is left to answer, so it
/// does not sit under 要你处理 until it goes stale.
#[test]
fn an_agent_gone_from_its_terminal_is_not_waiting() {
    let w = workspace(Some(content(Turn::Waiting)), None);
    assert_eq!(of(&w, &session(Some("t"), false), NOW), Status::Paused);
    let w = workspace(Some(content(Turn::Waiting)), Some(129));
    assert_eq!(of(&w, &session(Some("t"), false), NOW), Status::Error);
    // Its terminal's row is gone: nobody is left to answer either.
    let mut w = workspace(Some(content(Turn::Waiting)), None);
    w.terminals.clear();
    assert_eq!(of(&w, &session(Some("t"), true), NOW), Status::Paused);
    // Still at the prompt in its terminal: waiting.
    let w = workspace(Some(content(Turn::Waiting)), None);
    assert_eq!(of(&w, &session(Some("t"), true), NOW), Status::Waiting);
}

#[test]
fn an_exited_agent_does_not_look_running_while_its_shell_stays_open() {
    let w = workspace(Some(content(Turn::Running)), None);
    assert_eq!(of(&w, &session(Some("t"), false), NOW), Status::Paused);
    assert_eq!(of(&w, &session(Some("t"), true), NOW), Status::Running);
    assert_eq!(of(&w, &session(None, false), NOW), Status::Running);
    let exited = workspace(Some(content(Turn::Running)), Some(0));
    assert_eq!(of(&exited, &session(Some("t"), true), NOW), Status::Paused);
}

/// Before any conversation, a CLI asking to trust its folder is 要你处理 on its own
/// (Windows walk 11-24: it read 空闲 and was not counted); not once its space is put
/// aside, nor when no tab shows it.
#[test]
fn a_trust_prompt_in_a_tab_needs_you_without_a_conversation() {
    let mut w = workspace(None, None);
    w.tabs.push(crate::model::Tab {
        id: "tab".into(),
        space: "sp".into(),
        default_task: None,
        title: String::new(),
        layout: Some(crate::layout::Layout::Leaf("t".into())),
    });
    assert_eq!(of_terminal(&w, "t", true, None, NOW), Some(Status::Waiting));
    assert!(first_ask_needs_you(&w, "t", NOW));
    assert!(!first_ask_needs_you(&w, "elsewhere", NOW));
    w.quiet_spaces.insert("sp".into());
    assert!(!first_ask_needs_you(&w, "t", NOW));
}

#[test]
fn a_pane_offers_complete_unless_its_agent_works_asks_or_it_is_settled() {
    // 12-18: a Codex turn stopped by its usage limit reads 出错了, and its pane had no
    // 标记完成; done is yours to say whenever the Agent is not mid-turn or asking.
    let offered: Vec<_> = Status::ALL
        .into_iter()
        .filter(|g| g.offers_complete())
        .collect();
    assert_eq!(
        offered,
        [
            Status::Error,
            Status::Background,
            Status::Review,
            Status::Fresh,
            Status::Paused,
            Status::Stale,
            Status::Deferred,
        ]
    );
}

#[test]
fn a_todo_receipt_closes_only_its_original_idle_run_while_still_linked() {
    use crate::model::{Edit, OutcomeVersions};
    use std::sync::Arc;

    let mut w = crate::sample::every_state();
    w.outcome_versions = OutcomeVersions::begin("host".into());
    Arc::make_mut(w.content.get_mut("tasked").unwrap()).turn_key = "seen".into();
    let set = |outcome| Edit::SetTaskOutcome {
        id: "task".into(),
        outcome,
        seen: None,
    };
    w.edit(set(Outcome::Completed)).unwrap();
    let close = Edit::CloseTaskPane {
        task: "task".into(),
        task_version: w.task_outcome_version("task").unwrap(),
        run: w.agent_run("pty-tasked").unwrap(),
        turn: "seen".into(),
        failed_at: None,
        version: w.session_outcome_version("tasked").unwrap(),
        input: 0,
    };
    let keep = |change: fn(&mut Workspace)| {
        let mut facts = w.clone();
        change(&mut facts);
        let mut next = facts.clone();
        assert!(
            next.edit_with_snapshot(close.clone(), Some(&facts))
                .is_err()
        );
        assert!(next.terminal_tab("pty-tasked").is_some());
    };
    keep(|w| {
        w.edit(Edit::SetOutcome {
            id: "tasked".into(),
            seen: None,
            outcome: Outcome::Completed,
        })
        .unwrap();
    });
    keep(|w| w.agent_runs.get_mut("tasked").unwrap().token = "new".into());
    keep(|w| w.agent_runs.get_mut("tasked").unwrap().input = Some(1));
    keep(|w| w.agent_runs.get_mut("tasked").unwrap().input = None);
    keep(|w| Arc::make_mut(w.content.get_mut("tasked").unwrap()).turn_key = "next".into());
    keep(|w| Arc::make_mut(w.content.get_mut("tasked").unwrap()).live_pending = true);
    keep(|w| Arc::make_mut(w.content.get_mut("tasked").unwrap()).turn = Turn::Running);
    keep(|w| Arc::make_mut(w.content.get_mut("tasked").unwrap()).turn = Turn::Error);
    keep(|w| {
        w.edit(Edit::AssignTask {
            id: "tasked".into(),
            task: None,
        })
        .unwrap();
    });
    let mut changed = w.clone();
    changed.edit(set(Outcome::Open)).unwrap();
    changed.edit(set(Outcome::Completed)).unwrap();
    assert!(
        w.clone()
            .edit_with_snapshot(close.clone(), Some(&changed))
            .is_err()
    );
    let facts = w.clone();
    w.edit_with_snapshot(close, Some(&facts)).unwrap();
    assert!(w.terminal_tab("pty-tasked").is_none());
    assert_eq!(w.task_outcomes["task"], Outcome::Completed);
    assert_eq!(
        w.current_agent("pty-tasked").unwrap().outcome,
        Outcome::Open
    );
}

#[test]
fn marking_a_failed_turn_closes_only_its_own_idle_pane() {
    use crate::model::{Edit, OutcomeVersions};
    use std::sync::Arc;

    // Claude stopped on an account error. Codex is still running in the other split.
    let mut w = crate::sample::every_state();
    w.outcome_versions = OutcomeVersions::begin("host".into());
    let c = Arc::make_mut(w.content.get_mut("split").unwrap());
    c.turn = Turn::Error;
    c.turn_key = "failed".into();
    c.signal_at = NOW;
    let s = w.current_agent("pty-split").unwrap();
    assert_eq!(of(&w, s, NOW), Status::Error);
    assert!(!can_complete_review(&w, s, NOW));
    w.edit(Edit::SetOutcome {
        id: s.id.clone(),
        outcome: Outcome::Completed,
        seen: Some(w.seen_session(s)),
    })
    .unwrap();
    let close = Edit::CloseCompleted {
        run: w.agent_run("pty-split").unwrap(),
        turn: "failed".into(),
        failed_at: Some(NOW),
        version: w.session_outcome_version("split").unwrap(),
        input: 0,
    };
    // A normal completion (including one sent by an older window) saw no failure.
    let mut unseen = serde_json::to_value(&close).unwrap();
    unseen["CloseCompleted"]
        .as_object_mut()
        .unwrap()
        .remove("failed_at");
    let unseen = serde_json::from_value(unseen).unwrap();
    assert!(w.clone().edit_with_snapshot(unseen, Some(&w)).is_err());
    let keep = |change: fn(&mut Content)| {
        let mut facts = w.clone();
        change(Arc::make_mut(facts.content.get_mut("split").unwrap()));
        let mut next = w.clone();
        assert!(
            next.edit_with_snapshot(close.clone(), Some(&facts))
                .is_err()
        );
        assert!(next.terminal_tab("pty-split").is_some());
    };
    keep(|c| c.live_pending = true);
    keep(|c| c.background.get_or_insert_default().agents = 1);
    keep(|c| c.background.get_or_insert_default().monitors = 1);
    keep(|c| c.background.get_or_insert_default().shells = 1);
    keep(|c| c.signal_at += 1); // Another failure on the same turn during the animation.
    let facts = w.clone();
    w.edit_with_snapshot(close, Some(&facts)).unwrap();
    assert_eq!(w.tab_terminals("tab-split"), ["pty-split-two"]);
    assert_eq!(
        of(&w, w.current_agent("pty-split-two").unwrap(), NOW),
        Status::Running
    );
}
