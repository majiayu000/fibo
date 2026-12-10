use super::*;
use crate::content::now;
use crate::model::{AgentSession, Outcome, ProcessState};

const DAY: u64 = 86_400;

/// Every sample conversation once its tab is closed and its process ended.
fn ended() -> Workspace {
    let mut w = crate::sample::every_state();
    w.tabs.clear();
    for t in &mut w.terminals {
        t.state = ProcessState::Exited;
    }
    w
}

#[test]
fn nothing_open_or_recent_goes() {
    let w = crate::sample::every_state();
    let (sessions, terminals) = archivable(&w, now(), &HashSet::new(), &HashSet::new());
    assert!(
        sessions.is_empty() && terminals.is_empty(),
        "{sessions:?} {terminals:?}"
    );
    // Closed and ended, but moved less than 30 days ago: still here.
    let (sessions, _) = archivable(&ended(), now() + 29 * DAY, &HashSet::new(), &HashSet::new());
    assert!(sessions.is_empty(), "{sessions:?}");
}

#[test]
fn after_thirty_days_only_what_still_holds_you_stays() {
    let w = ended();
    let (sessions, terminals) = archivable(&w, now() + 31 * DAY, &HashSet::new(), &HashSet::new());
    for s in &w.agent_sessions {
        let stays = matches!(s.outcome, Outcome::Deferred { .. }) || s.task.is_some();
        assert_eq!(!sessions.contains(&s.id), stays, "{}", s.id);
        // A terminal never goes before its conversation.
        let terminal = s.terminal.as_ref().unwrap();
        assert_eq!(!terminals.contains(terminal), stays, "{terminal}");
    }
}

#[test]
fn a_terminal_still_open_or_awaited_keeps_its_conversation() {
    let mut w = ended();
    w.terminals
        .iter_mut()
        .find(|t| t.id == "pty-waiting")
        .unwrap()
        .state = ProcessState::Running;
    let held = HashSet::from(["pty-error".to_owned()]);
    w.pinned_terminals = Some(vec!["pty-renamed".into()]);
    let (sessions, terminals) = archivable(&w, now() + 60 * DAY, &held, &HashSet::new());
    for id in ["waiting", "error", "renamed"] {
        assert!(!sessions.contains(id), "{id}");
        assert!(!terminals.contains(&format!("pty-{id}")), "{id}");
    }
}

#[test]
fn a_closed_todo_no_longer_holds_its_conversation() {
    let mut w = ended();
    w.task_outcomes.insert("task".into(), Outcome::Completed);
    let (sessions, _) = archivable(&w, now() + 31 * DAY, &HashSet::new(), &HashSet::new());
    assert!(sessions.contains("tasked"));
}

#[test]
fn archive_leaves_out_rows_and_content() {
    let mut w = ended();
    assert!(archive(&mut w, now() + 31 * DAY, &HashSet::new()));
    assert!(
        w.agent_sessions
            .iter()
            .all(|s| w.content.contains_key(&s.id) || s.id == "fresh")
    );
    assert!(!w.content.contains_key("closed"));
    assert!(!archive(&mut w, now() + 31 * DAY, &HashSet::new()));
}

#[test]
fn a_conversation_back_from_the_archive_keeps_what_you_gave_it() {
    let mut w = ended();
    let archived = w
        .agent_sessions
        .iter()
        .find(|s| s.id == "renamed")
        .cloned()
        .unwrap();
    let terminal = w.terminals.iter().find(|t| t.id == "pty-renamed").cloned();
    archive(&mut w, now() + 31 * DAY, &HashSet::new());
    assert!(!w.agent_sessions.iter().any(|s| s.id == "renamed"));
    // Its log moved: recognition made a new row for the same CLI conversation.
    let made = AgentSession {
        id: "new-id".into(),
        terminal: None,
        current: false,
        name: String::new(),
        outcome: Outcome::Open,
        updated: now() + 31 * DAY,
        ..archived.clone().into_inner()
    };
    w.observe_agent(made).unwrap();
    w.content
        .insert("new-id".into(), w.content.values().next().unwrap().clone());
    readopt(&mut w, "new-id", archived.clone().into_inner(), terminal).unwrap();
    let back = w
        .agent_sessions
        .iter()
        .filter(|s| s.cli_session_id == archived.cli_session_id)
        .collect::<Vec<_>>();
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].id, "renamed");
    assert_eq!(back[0].name, archived.name);
    assert_eq!(back[0].terminal.as_deref(), Some("pty-renamed"));
    assert_eq!(back[0].updated, now() + 31 * DAY);
    assert!(w.content.contains_key("renamed") && !w.content.contains_key("new-id"));
    assert!(w.terminals.iter().any(|t| t.id == "pty-renamed"));
}

#[test]
fn restart_markers_stay_for_recoverable_terminals_and_go_when_archived() {
    let mut w = ended();
    w.pinned_terminals = Some(vec!["pty-waiting".into()]);
    w.lost_agents.insert("pty-waiting".into(), None);
    w.lost_agents
        .insert("pty-closed".into(), Some("closed".into()));
    let mut shell = w.terminals[0].clone();
    shell.id = "pty-shell".into();
    shell.state = ProcessState::Interrupted;
    w.lost_agents.insert(shell.id.clone(), None);
    w.terminals.push(shell);

    let (_, recent) = archivable(&w, now() + 29 * DAY, &HashSet::new(), &HashSet::new());
    assert!(!recent.contains("pty-closed"));

    let (sessions, terminals) = archivable(&w, now() + 31 * DAY, &HashSet::new(), &HashSet::new());
    assert!(!terminals.contains("pty-waiting"));
    assert!(terminals.contains("pty-closed"));
    assert!(!terminals.contains("pty-shell"));

    assert!(leave_out(&mut w, &sessions, &terminals));
    assert!(w.lost_agents.contains_key("pty-waiting"));
    assert!(!w.lost_agents.contains_key("pty-closed"));
    assert_eq!(w.lost_agents.get("pty-shell"), Some(&None));
}

#[test]
fn a_conversation_resumed_elsewhere_no_longer_belongs_to_the_lost_pane() {
    let mut w = crate::sample::every_state();
    let mut recovery = w
        .agent_sessions
        .iter()
        .find(|s| s.id == "review")
        .unwrap()
        .clone();
    w.agent_sessions
        .iter_mut()
        .find(|s| s.id == "review")
        .unwrap()
        .current = false;
    for terminal in w
        .terminals
        .iter_mut()
        .filter(|t| ["pty-review", "pty-closed"].contains(&t.id.as_str()))
    {
        terminal.state = ProcessState::Interrupted;
        w.lost_agents
            .insert(terminal.id.clone(), Some(recovery.id.clone()));
    }
    w.tabs.retain(|t| t.id != "tab-closed");
    w.agent_sessions.retain(|s| s.id != "fresh");
    recovery.terminal = Some("pty-fresh".into());
    // The first sighting in a live replacement is what retires the old suggestions.
    w.observe_agent(recovery.into_inner()).unwrap();
    assert_eq!(w.current_agent("pty-fresh").unwrap().id, "review");
    assert_eq!(w.lost_agents.get("pty-review"), Some(&None));
    assert!(!w.lost_agents.contains_key("pty-closed"));
    assert!(
        w.terminal_tab("pty-review").is_some(),
        "the old pane remains a shell"
    );
}

#[test]
fn archiving_keeps_session_metadata_and_prunes_terminal_only_maps() {
    let mut w = ended();
    w.seen_turns.insert("closed".into(), "t1".into());
    w.seen_turns.insert("deferred".into(), "t2".into());
    w.agent_launch
        .insert("closed".into(), vec!["--model".into(), "x".into()]);
    w.agent_launch
        .insert("deferred".into(), vec!["--model".into(), "y".into()]);
    w.review_branches.insert("closed".into(), "deferred".into());
    w.pending_tasks.insert("pty-closed".into(), None);
    w.pending_tasks.insert("pty-deferred".into(), None);
    w.agent_starts.insert(
        "pty-closed".into(),
        crate::model::AgentStart::new(crate::model::Agent::Codex, None),
    );
    w.agent_starts.insert(
        "pty-deferred".into(),
        crate::model::AgentStart::new(crate::model::Agent::Codex, None),
    );

    assert!(archive(&mut w, now() + 31 * DAY, &HashSet::new()));
    assert!(!w.agent_sessions.iter().any(|s| s.id == "closed"));
    assert_eq!(w.seen_turns.get("closed").map(String::as_str), Some("t1"));
    assert!(w.seen_turns.contains_key("deferred"));
    assert!(w.agent_launch.contains_key("closed"));
    assert!(w.agent_launch.contains_key("deferred"));
    assert_eq!(
        w.review_branches.get("closed").map(String::as_str),
        Some("deferred")
    );
    assert!(!w.pending_tasks.contains_key("pty-closed"));
    assert!(w.pending_tasks.contains_key("pty-deferred"));
    assert!(!w.agent_starts.contains_key("pty-closed"));
    assert!(w.agent_starts.contains_key("pty-deferred"));
}
