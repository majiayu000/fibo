use super::*;
use crate::agent::Agent;
use crate::content::{Turn, now};
use crate::sample::every_state;
use std::sync::Arc;

fn session<'a>(w: &'a mut Workspace, id: &str) -> &'a mut AgentSession {
    w.agent_sessions.iter_mut().find(|s| s.id == id).unwrap()
}
/// Its Agent left the terminal, as the host records it.
fn end(w: &mut Workspace, id: &str) {
    session(w, id).current = false;
}
fn in_background(w: &mut Workspace, id: &str) {
    let s = session(w, id);
    s.current = false;
    s.terminal = None;
    let cli_session_id = s.cli_session_id.clone();
    w.background_jobs.push(BackgroundJob {
        runtime: Agent::Claude,
        cli_session_id,
        id: format!("job-{id}"),
    });
}
fn external(w: &mut Workspace, id: &str) {
    let s = session(w, id);
    s.current = false;
    s.terminal = None;
}
fn find(w: &Workspace, id: &str) -> Option<rp::Other> {
    (others(w, now()).rows.into_iter()).find(|o| o.session == id)
}
fn terminal<'a>(w: &'a mut Workspace, id: &str) -> &'a mut Terminal {
    w.terminals.iter_mut().find(|t| t.id == id).unwrap()
}

#[test]
fn a_conversation_in_a_running_terminal_is_a_card_and_never_here() {
    let w = every_state();
    let cards = remote_cards::cards(&w, &Default::default(), now());
    for o in others(&w, now()).rows {
        assert!(
            cards
                .iter()
                .all(|c| c.session.as_deref() != Some(&o.session))
        );
    }
}

#[test]
fn an_agent_gone_from_its_terminal_leaves_the_conversation_with_how_it_ended() {
    let mut w = every_state();
    assert!(find(&w, "review").is_none());
    end(&mut w, "review");
    let o = find(&w, "review").unwrap();
    assert_eq!(o.kind, OtherKind::Ended);
    assert_eq!(o.detail, "Agent 已退出");
    assert!(o.resumable && !o.needs_you, "it left you nothing to answer");
    assert_eq!(o.title, w.session_title(session(&mut w.clone(), "review")));

    terminal(&mut w, "pty-review").state = ProcessState::Exited;
    assert_eq!(find(&w, "review").unwrap().detail, "终端已关闭");
    terminal(&mut w, "pty-review").exit_code = Some(3);
    let failed = find(&w, "review").unwrap();
    assert_eq!(failed.detail, "终端已退出 · 退出码 3");
    assert_eq!(failed.status, "error", "the state stays core's");
    terminal(&mut w, "pty-review").state = ProcessState::Interrupted;
    assert_eq!(
        find(&w, "review").unwrap().detail,
        "电脑上的 Fibo 重启时断开了"
    );
    w.terminals.retain(|t| t.id != "pty-review");
    assert_eq!(find(&w, "review").unwrap().detail, "终端已关闭");
}

#[test]
fn a_failed_one_also_says_what_it_stopped_on_and_a_reused_terminal_names_it() {
    let mut w = every_state();
    let at = now();
    end(&mut w, "error");
    let c = Arc::make_mut(w.content.get_mut("error").unwrap());
    c.error = "You've hit your 5-hour limit · resets 9pm (Asia/Shanghai)".into();
    c.signal_at = at;
    let o = find(&w, "error").unwrap();
    assert!(
        o.detail.starts_with("Agent 已退出 · 额度用完"),
        "{}",
        o.detail
    );
    // Another conversation took its terminal over (`/clear`, a new Agent there).
    session(&mut w, "running").terminal = Some("pty-error".into());
    assert!(
        (find(&w, "error").unwrap().detail).starts_with("它的终端换成了另一段对话"),
        "{}",
        find(&w, "error").unwrap().detail
    );
}

/// 稍后再看 is off the board, but the phone has a group for it.
#[test]
fn one_put_off_stays_listed_as_put_off() {
    let mut w = every_state();
    end(&mut w, "deferred");
    let o = find(&w, "deferred").unwrap();
    assert_eq!(
        (o.status.as_str(), o.outcome.as_deref()),
        ("deferred", Some("deferred"))
    );
    assert!(!o.needs_you);
}

#[test]
fn a_deferred_background_prompt_stays_reachable_without_counting_until_due() {
    let mut w = every_state();
    in_background(&mut w, "deferred");
    let o = find(&w, "deferred").unwrap();
    assert_eq!(o.outcome.as_deref(), Some("deferred"));
    assert_eq!(o.phase, rp::Phase::Waiting);
    assert!(!o.needs_you);
    let due = others(&w, now() + 3601);
    assert!(
        due.rows
            .iter()
            .any(|o| o.session == "deferred" && o.needs_you)
    );
}

/// The gap this file is for: the desktop counts it in 要你处理, the phone had nothing.
#[test]
fn a_background_conversation_that_asks_needs_you_as_the_desktop_counts_it() {
    let mut w = every_state();
    in_background(&mut w, "waiting");
    let o = find(&w, "waiting").unwrap();
    assert_eq!(
        (o.kind, o.phase),
        (OtherKind::Background, rp::Phase::Waiting)
    );
    assert!(o.needs_you && w.needs_you(session(&mut w.clone(), "waiting"), now()));
    assert_eq!(o.detail, "继续吗？");
    assert!(o.resumable, "Claude attaches to it");
    assert!(
        (w.resume_command(session(&mut w.clone(), "waiting"))).contains("attach")
            && w.resume_command(session(&mut w.clone(), "waiting"))
                .contains("job-waiting"),
        "and never forks a second copy"
    );
    // A CLI that cannot attach is not offered: `open` would resume a second copy.
    session(&mut w, "waiting").runtime = Agent::Codex;
    w.background_jobs[0].runtime = Agent::Codex;
    assert!(!find(&w, "waiting").unwrap().resumable);
}

#[test]
fn what_a_background_one_asks_goes_out_without_its_secrets() {
    let mut w = every_state();
    in_background(&mut w, "waiting");
    Arc::make_mut(w.content.get_mut("waiting").unwrap()).approval =
        "Run curl -H 'Authorization: Bearer abcdefgh12345678'?".into();
    let detail = find(&w, "waiting").unwrap().detail;
    assert!(detail.starts_with("Run curl") && !detail.contains("abcdefgh12345678"));
}

#[test]
fn one_running_in_another_program_is_read_only_and_a_quiet_log_is_history() {
    let mut w = every_state();
    external(&mut w, "running");
    let o = find(&w, "running").unwrap();
    assert_eq!(o.kind, OtherKind::External);
    assert!(!o.resumable && !o.needs_you);
    assert_eq!((o.outcome_seen, o.outcome_version), (None, None));
    let c = Arc::make_mut(w.content.get_mut("running").unwrap());
    c.turn = Turn::Completed;
    assert!(find(&w, "running").is_none());
}

#[test]
fn hidden_and_put_aside_ones_stay_off() {
    let mut w = every_state();
    end(&mut w, "hidden");
    end(&mut w, "review");
    in_background(&mut w, "waiting");
    assert!(find(&w, "hidden").is_none());
    assert!(find(&w, "review").is_some() && find(&w, "waiting").is_some());
    w.spaces.push(Space {
        id: "kept".into(),
        name: "留着".into(),
        cwd: "/kept".into(),
    });
    w.edit(Edit::SetSpaceQuiet {
        id: "space".into(),
        quiet: true,
    })
    .unwrap();
    assert!(others(&w, now()).rows.is_empty());
}

#[test]
fn a_background_question_survives_a_full_page_of_newer_external_runs() {
    let mut w = every_state();
    in_background(&mut w, "waiting");
    let template = session(&mut w, "running").clone();
    let at = now();
    Arc::make_mut(w.content.get_mut("waiting").unwrap()).updated = at - 60;
    for i in 0..MOST {
        let id = format!("external-{i}");
        w.agent_sessions.push(
            AgentSession {
                id: id.clone(),
                cli_session_id: id.clone(),
                current: false,
                terminal: None,
                updated: at,
                ..template.clone()
            }
            .into(),
        );
        w.content.insert(id, w.content["running"].clone());
    }
    let all = others(&w, at);
    assert_eq!(all.rows.len(), MOST);
    assert!(all.more > 0);
    assert!(
        all.rows
            .iter()
            .any(|o| o.session == "waiting" && o.needs_you)
    );
}

#[test]
fn the_list_is_bounded_and_says_how_many_it_left_out() {
    let mut w = every_state();
    in_background(&mut w, "waiting");
    let template = w.agent_sessions.iter().find(|s| s.id == "review").unwrap();
    let template = (**template).clone();
    let content = w.content.get("review").unwrap().clone();
    let at = now();
    let before = others(&w, at).rows.len();
    for i in 0..MOST + 5 {
        let id = format!("old-{i}");
        let mut c = (*content).clone();
        c.updated = at - 60 * i as u64;
        // The last two fell out of the days it goes back.
        if i >= MOST + 3 {
            c.updated = at - RECENT_SECS - 10;
        }
        c.turn_started = c.updated;
        w.agent_sessions.push(
            AgentSession {
                id: id.clone(),
                cli_session_id: id.clone(),
                current: false,
                updated: 0,
                ..template.clone()
            }
            .into(),
        );
        w.content.insert(id, Arc::new(c));
    }
    let all = others(&w, at);
    assert_eq!(all.rows.len(), MOST);
    assert_eq!(all.more, before + 5);
    assert!(
        all.rows.iter().any(|o| o.session == "waiting"),
        "what still runs is never the one left out"
    );
    assert!(all.rows.iter().any(|o| o.session == "old-0"));
    assert!(
        !all.rows
            .iter()
            .any(|o| o.session == format!("old-{}", MOST + 4))
    );
}

fn shell(w: &mut Workspace, id: &str) {
    w.terminals.push(Terminal {
        id: id.into(),
        space: "space".into(),
        argv: vec![],
        cwd: "/project".into(),
        pid: None,
        state: ProcessState::Running,
        exit_code: None,
        error: None,
    });
}

#[test]
fn an_agent_that_never_came_up_is_said_with_the_words_it_was_given() {
    let mut w = every_state();
    shell(&mut w, "t");
    let at = now();
    let start = AgentStart {
        at,
        ..AgentStart::new(Agent::Claude, Some("修登录".into()))
    };
    let mut seen = RecognitionStatus::default();
    let said = |w: &Workspace, seen: &RecognitionStatus, at| {
        let cards = remote_cards::cards(w, seen, at);
        cards.into_iter().find(|c| c.id == "t").unwrap().launch
    };
    assert_eq!(said(&w, &seen, at), None, "a plain shell");
    w.agent_starts.insert("t".into(), start.clone());
    assert_eq!(said(&w, &seen, at).unwrap().state, LaunchState::Starting);
    let late = said(&w, &seen, at + LATE_SECS).unwrap();
    assert_eq!(late.state, LaunchState::Late);
    assert_eq!(late.prompt.as_deref(), Some("修登录"));
    // Recognized but with no conversation yet: the card's `agent` and `note` say it.
    seen.terminal_agents.insert("t".into(), Agent::Claude);
    assert_eq!(said(&w, &seen, at + LATE_SECS), None);
    seen.terminal_agents.clear();

    w.agent_starts.clear();
    let ended = |exit| EndedStart {
        start: start.clone(),
        exit,
        server_shutting_down: false,
        at,
    };
    for (exit, state, line) in [
        (Some(127), LaunchState::Failed, "找不到这个命令"),
        (Some(1), LaunchState::Failed, "退出码 1"),
        (Some(0), LaunchState::Exited, "没有开始对话"),
        (Some(130), LaunchState::Exited, "没有开始对话"),
        (None, LaunchState::Exited, "没有开始对话"),
    ] {
        seen.terminal_launches.insert("t".into(), ended(exit));
        let launch = said(&w, &seen, at).unwrap();
        assert_eq!(launch.state, state, "{exit:?}");
        assert!(launch.line.contains(line), "{}", launch.line);
        assert_eq!(launch.prompt.as_deref(), Some("修登录"));
    }
    assert_eq!(said(&w, &seen, at + FAILED_SECS + 1), None);
    // The user typed an Agent there since, and it too has left: that is an ended conversation.
    session(&mut w, "review").terminal = Some("t".into());
    end(&mut w, "review");
    assert_eq!(said(&w, &seen, at), None);
}

#[test]
fn a_failed_resume_bound_in_the_same_second_is_not_a_later_use() {
    let mut w = every_state();
    let s = session(&mut w, "review");
    s.runtime = Agent::Codex;
    s.current = false;
    let start = AgentStart::resuming(s.runtime, &s.cli_session_id);
    let at = w.session_updated(w.agent_sessions.iter().find(|s| s.id == "review").unwrap());
    let mut seen = RecognitionStatus::default();
    let mut ended: EndedStart =
        serde_json::from_value(serde_json::json!({"start": start, "at": at, "exit": 1})).unwrap();
    assert!(!ended.server_shutting_down);
    ended.server_shutting_down = true;
    seen.terminal_launches.insert("pty-review".into(), ended);
    let said = |w: &Workspace| launch(w, &seen, "pty-review", at);
    assert!(said(&w).unwrap().line.contains("serverShuttingDown"));
    session(&mut w, "review").cli_session_id = "another".into();
    assert!(said(&w).is_none());
}

#[test]
fn one_on_its_way_back_is_not_offered_again_and_its_terminal_names_it() {
    let mut w = every_state();
    end(&mut w, "review");
    shell(&mut w, "t");
    assert!(find(&w, "review").unwrap().resumable);
    let start = AgentStart::resuming(Agent::Claude, "cli-review");
    w.agent_starts.insert("t".into(), start);
    assert!(!find(&w, "review").unwrap().resumable);
    let launch = launch(&w, &Default::default(), "t", now()).unwrap();
    assert_eq!(launch.session.as_deref(), Some("review"));
}

/// A phone that held a card needs the tab's space to say it was put aside, when the
/// conversation is listed under another.
#[test]
fn a_card_names_the_space_that_would_quiet_it_when_it_is_another() {
    let mut w = every_state();
    w.spaces.push(Space {
        id: "other".into(),
        name: "另一个".into(),
        cwd: "/other".into(),
    });
    let home = |w: &Workspace| {
        let cards = remote_cards::cards(w, &Default::default(), now());
        (cards.into_iter().find(|c| c.id == "pty-review").unwrap()).home
    };
    assert_eq!(home(&w), None);
    let tab = w.tabs.iter_mut().find(|t| t.id == "tab-review").unwrap();
    tab.space = "other".into();
    assert_eq!(home(&w).as_deref(), Some("other"));
}

#[test]
fn due_background_is_visible() {
    let mut w = every_state();
    let at = now();
    in_background(&mut w, "review");
    w.change_outcome(
        "review",
        Outcome::Deferred {
            reason: "later".into(),
            until: at + 5,
        },
        at,
        "snooze",
    )
    .unwrap();
    let read = |w: &Workspace, at| {
        let item = others(w, at)
            .rows
            .into_iter()
            .find(|o| o.session == "review")
            .unwrap();
        serde_json::to_value(item).unwrap()
    };
    let before = read(&w, at + 4);
    assert_eq!(before["outcome"], "deferred");
    assert!(before.get("reminder_due").is_none());
    assert_eq!(read(&w, at + 5)["reminder_due"], true);
    assert!(w.expire_outcomes(at + 5));
    let due = read(&w, at + 5);
    assert_eq!(due["outcome"], "open");
    assert_eq!(due["status"], "review");
    assert_eq!(due["reminder_due"], true);
    assert_eq!(read(&w, at + 6), due);
    Arc::make_mut(w.content.get_mut("review").unwrap()).turn_started = at + 7;
    assert!(read(&w, at + 8).get("reminder_due").is_none());
}
