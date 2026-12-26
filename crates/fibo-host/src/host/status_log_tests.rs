use super::*;
use fibo_core::content::Turn;
use fibo_core::model::{Agent, AgentSession, Outcome, Terminal};
use std::sync::Arc;

fn workspace() -> Workspace {
    let mut w = Workspace::default();
    w.terminals.push(Terminal {
        id: "t1".into(),
        space: String::new(),
        argv: vec![],
        cwd: "/tmp".into(),
        pid: None,
        state: ProcessState::Running,
        exit_code: None,
        error: None,
    });
    w.agent_sessions.push(
        AgentSession {
            id: "s1".into(),
            runtime: Agent::Claude,
            cli_session_id: "c".into(),
            terminal: Some("t1".into()),
            current: true,
            task: None,
            outcome: Outcome::Open,
            updated: 100,
            cwd: "/tmp".into(),
            transcript: "f".into(),
            binding: None,
            name: "a title that must not be logged".into(),
        }
        .into(),
    );
    w
}
fn set_turn(w: &mut Workspace, turn: Turn, signal: &str, detail: &str) {
    let c = Arc::make_mut(w.content.entry("s1".into()).or_default());
    c.turn = turn;
    c.updated = 100;
    c.turn_started = 100;
    c.signal = signal.into();
    c.signal_at = 100;
    c.signal_detail = detail.into();
}

#[test]
fn a_state_change_names_its_rule_and_signal_once() {
    let mut log = StatusLog::default();
    let mut w = workspace();
    set_turn(&mut w, Turn::Running, "Hook", "事件：UserPromptSubmit");
    let first = log.changes(&w, 100);
    assert_eq!(
        first,
        [
            "session s1 (Claude Code) in t1: - -> Running; rule: live: turn runs; turn set by Hook at 100 (事件：UserPromptSubmit)",
            "terminal t1 running, shows s1",
        ]
    );
    assert!(log.changes(&w, 100).is_empty(), "no change, no line");
    set_turn(
        &mut w,
        Turn::Waiting,
        "画面",
        "规则：choice 选项菜单（内置）\n看到：secret screen text",
    );
    let lines = log.changes(&w, 101);
    assert_eq!(
        lines,
        ["session s1 (Claude Code) in t1: Running -> Waiting; rule: live: turn waits; turn set by 画面 at 100 (规则：choice 选项菜单（内置）)"]
    );
}

#[test]
fn what_quotes_the_conversation_stays_out() {
    let mut log = StatusLog::default();
    let mut w = workspace();
    set_turn(
        &mut w,
        Turn::Completed,
        "日志",
        "记录：the user's own words",
    );
    let text = log.changes(&w, 100).join("\n");
    assert!(text.contains("turn set by 日志 at 100"), "{text}");
    assert!(!text.contains("own words"), "{text}");
    assert!(!text.contains("title"), "{text}");
    set_turn(
        &mut w,
        Turn::Waiting,
        "Hook",
        "事件：Notification（Claude needs your permission to rm -rf x）",
    );
    let text = log.changes(&w, 101).join("\n");
    assert!(text.contains("(事件：Notification)"), "{text}");
    assert!(!text.contains("rm -rf"), "{text}");
}

#[test]
fn a_terminal_switching_or_ending_is_said() {
    let mut log = StatusLog::default();
    let mut w = workspace();
    log.changes(&w, 100);
    w.agent_sessions[0].current = false;
    let lines = log.changes(&w, 100);
    assert_eq!(lines, ["terminal t1 shows no session (was s1)"]);
    w.terminals[0].state = ProcessState::Exited;
    w.terminals[0].exit_code = Some(1);
    assert_eq!(
        log.changes(&w, 100),
        ["terminal t1 ended: Exited, exit code Some(1)"]
    );
}

/// The log reads `current_snapshot`, a few rows of the thousands clients are sent. It has to
/// say what it said reading them all, with what is only on a screen laid over it.
#[test]
fn the_sessions_current_in_a_terminal_say_all_there_is_to_log() {
    let (mut host, root) = crate::host::tests::fixture();
    host.workspace = fibo_core::sample::every_state();
    let now = fibo_core::content::now();
    let elsewhere = crate::host::tests::session("elsewhere", now, None, false);
    host.workspace.agent_sessions.push(elsewhere.into());
    let id = "pty-review";
    host.bind_process(std::process::id(), id, "review");
    let text = include_str!("../../tests/fixtures/screens/claude/approval-bash.txt");
    let asks = crate::screen_rules::explain(crate::screen_rules::bundled(Agent::Claude), text);
    host.set_screen_wait(id, Some(asks)).unwrap();
    let (all, current) = (host.snapshot(), host.current_snapshot());
    assert!(current.agent_sessions.len() < all.agent_sessions.len());
    let lines = StatusLog::default().changes(&all, now);
    let asked = format!("in {id}: - -> Waiting; rule: live: turn waits; turn set by 画面");
    assert!(lines.iter().any(|l| l.contains(&asked)), "{lines:#?}");
    assert_eq!(StatusLog::default().changes(&current, now), lines);
    drop(host);
    std::fs::remove_dir_all(root).unwrap();
}
