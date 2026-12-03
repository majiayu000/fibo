//! A Claude conversation its daemon runs outside every terminal (`claude --bg`, `/fork`).
use super::*;
use crate::content::{Content, Quote, Turn};
use crate::status::{self, Status};
use std::sync::Arc;

const NOW: u64 = 10 * 86400;

fn forked() -> AgentSession {
    AgentSession {
        id: "s".into(),
        runtime: Agent::Claude,
        cli_session_id: "d35ea0f6-ba49-4300-9b01-0c2898a12993".into(),
        terminal: None,
        current: false,
        task: None,
        outcome: Outcome::Open,
        updated: NOW - 3600,
        cwd: "/w".into(),
        transcript: "f".into(),
        name: String::new(),
        binding: None,
    }
}

/// 12-03: a `/fork` asked its question an hour ago and waited in the daemon. With no pane
/// on it the window left it out, and opening it resumed a second copy.
#[test]
fn a_conversation_run_in_the_background_is_attached_to_and_asks_for_you() {
    let s = forked();
    let mut w = Workspace::default();
    w.content.insert(
        s.id.clone(),
        Arc::new(Content {
            updated: NOW - 3600,
            turn_started: NOW - 3600,
            turn: Turn::Waiting,
            asks: vec![Quote::default()],
            interactive: true,
            ..Default::default()
        }),
    );
    assert!(!w.resume_command(&s).contains(" attach "));
    assert!(!status::asks_for_you(&w, &s, NOW));

    w.background_jobs.push(BackgroundJob {
        runtime: s.runtime,
        cli_session_id: s.cli_session_id.clone(),
        id: "d35ea0f6".into(),
    });
    let attach = w.resume_command(&s);
    assert!(attach.starts_with("claude attach ") && attach.contains("d35ea0f6"));
    assert_eq!(status::of(&w, &s, NOW), Status::Waiting);
    assert!(status::asks_for_you(&w, &s, NOW));

    // Another CLI's conversation with the same id is not that job.
    let other = AgentSession {
        runtime: Agent::Codex,
        ..s
    };
    assert_eq!(w.background_job(&other), None);
}
