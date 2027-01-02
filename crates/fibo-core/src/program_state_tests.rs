use super::*;
use crate::content::Background;
use crate::model::{Agent, AgentSession, Outcome, ProcessState, Terminal, Workspace};
use crate::status;

fn report(state: &str) -> ProgramReport {
    ProgramReport {
        child_pending: false,
        state: state.into(),
        kind: None,
        progress: None,
        app: "script".into(),
        title: String::new(),
        msg: String::new(),
        since: 5,
    }
}
fn content(turn: Turn) -> Content {
    Content {
        updated: 1,
        turn_started: 1,
        turn,
        asks: vec![crate::content::Quote::default()],
        ..Default::default()
    }
}
/// The state of a conversation in a running terminal after its program said `state`.
fn bound(mut c: Content, state: &str) -> Status {
    apply(&mut c, &report(state));
    let mut w = Workspace::default();
    w.terminals.push(Terminal {
        id: "t".into(),
        space: String::new(),
        argv: vec![],
        cwd: "/tmp".into(),
        pid: None,
        state: ProcessState::Running,
        exit_code: None,
        error: None,
    });
    w.content.insert("s".into(), std::sync::Arc::new(c));
    let s = AgentSession {
        id: "s".into(),
        runtime: Agent::Codex,
        cli_session_id: "c".into(),
        terminal: Some("t".into()),
        current: true,
        task: None,
        outcome: Outcome::Open,
        updated: 1,
        cwd: "/tmp".into(),
        transcript: "f".into(),
        binding: None,
        name: String::new(),
    };
    status::of(&w, &s, 1)
}

#[test]
fn unbound_idle_is_paused() {
    assert_eq!(of_program("idle"), Status::Paused);
    assert_eq!(of_program("done"), Status::Review);
}

#[test]
fn bound_idle_reads_as_unbound_idle() {
    assert_eq!(bound(content(Turn::Running), "idle"), of_program("idle"));
    assert_eq!(bound(content(Turn::Waiting), "idle"), of_program("idle"));
    assert_eq!(bound(content(Turn::Running), "done"), of_program("done"));
}

#[test]
fn idle_keeps_a_background_in_flight() {
    let mut c = content(Turn::Completed);
    c.background = Some(Background {
        crons: 1,
        ..Default::default()
    });
    assert_eq!(bound(c, "idle"), Status::Background);
}

/// Claude Code 2.1.358 with a server or a one-shot cron left: 等你验收 with no word of either
/// (12-29 phone walk).
#[test]
fn done_keeps_what_the_turn_left() {
    let left = |b: Background| {
        let mut c = content(Turn::Running);
        c.background = Some(b);
        c
    };
    let server = left(Background {
        shells: 1,
        ..Default::default()
    });
    let mut said = server.clone();
    apply(&mut said, &report("done"));
    assert_eq!(said.left_behind().as_deref(), Some("后台留着 1 个进程"));
    assert_eq!(bound(server, "done"), Status::Review);
    let cron = || {
        left(Background {
            crons: 1,
            ..Default::default()
        })
    };
    assert_eq!(bound(cron(), "done"), Status::Background);
    // Asking or failed is about the turn itself.
    assert_eq!(bound(cron(), "blocked"), Status::Waiting);
    assert_eq!(bound(cron(), "error"), Status::Error);
}

#[test]
fn only_a_visible_failure_can_be_acknowledged() {
    let mut c = content(Turn::Error);
    apply(&mut c, &report("idle"));
    assert_eq!(c.turn, Turn::Error);
    assert!(!c.live_pending);
    apply(&mut c, &report("done"));
    assert_eq!(c.turn, Turn::Completed);
    assert!(c.live_pending);
}

#[test]
fn a_reported_error_only_releases_an_idle_turn() {
    let mut r = report("error");
    for turn in [Turn::Completed, Turn::Error, Turn::Interrupted] {
        let mut c = content(turn);
        apply(&mut c, &r);
        assert_eq!(c.failed_at(), Some(r.since));
        assert!(!c.live_pending);
    }
    for turn in [Turn::Running, Turn::Waiting] {
        let mut c = content(turn);
        apply(&mut c, &r);
        assert!(c.live_pending);
    }
    r.child_pending = true;
    let mut c = content(Turn::Error);
    apply(&mut c, &r);
    assert!(c.live_pending);
}

#[test]
fn idle_before_any_turn_stays_fresh() {
    assert_eq!(bound(Content::default(), "idle"), Status::Fresh);
}

#[test]
fn working_starts_no_turn_its_log_has_not() {
    // Codex says working for a few seconds between turns: what the log says stands.
    assert_eq!(bound(content(Turn::Completed), "working"), Status::Review);
    assert_eq!(bound(content(Turn::Interrupted), "working"), Status::Paused);
    assert_eq!(bound(Content::default(), "working"), Status::Fresh);
    // A dialog answered: the turn runs again before its log says so.
    assert_eq!(bound(content(Turn::Waiting), "working"), Status::Running);
    assert_eq!(bound(content(Turn::Running), "working"), Status::Running);
    // Asking and failing still come from the program first.
    assert_eq!(bound(content(Turn::Completed), "blocked"), Status::Waiting);
}

/// As Claude Code writes them, found in the log of texts no rule knew.
#[test]
fn what_it_waits_for_is_told_without_the_marks_of_who_said_it() {
    for (waiting, told) in [
        (
            "approve Read: /work/shop/cart.py（程序上报）",
            Wait::Approval("Read: /work/shop/cart.py"),
        ),
        ("approve plan（程序上报）", Wait::Approval("plan")),
        (
            "answer: Pick one color? (red · green)（程序上报）",
            Wait::Question("Pick one color? (red · green)"),
        ),
        (
            "Do you want to proceed?（画面上的提示）",
            Wait::Question("Do you want to proceed?"),
        ),
        ("几天内能退货？", Wait::Question("几天内能退货？")),
    ] {
        assert_eq!(wait(waiting), told);
    }
}
