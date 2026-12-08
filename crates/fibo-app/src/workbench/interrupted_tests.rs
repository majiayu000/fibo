//! A pane the host lost picks up the conversation it ran (moved out of `tests.rs`, which
//! is at the file size limit).
use super::tests::fixture;
use super::*;

#[test]
fn a_reopened_pane_resumes_its_latest_open_conversation() {
    let mut w = fixture();
    // Only a finished conversation ran there: reopen a plain shell.
    assert!(interrupted_session(&w, "t1").is_none());
    let mut open = AgentSession::clone(&w.agent_sessions[0]);
    open.outcome = Outcome::Open;
    let older = AgentSession {
        id: "older".into(),
        updated: 2,
        ..open.clone()
    };
    let latest = AgentSession {
        id: "latest".into(),
        updated: 3,
        ..open.clone()
    };
    let elsewhere = AgentSession {
        id: "elsewhere".into(),
        terminal: Some("t0".into()),
        updated: 9,
        ..open
    };
    w.agent_sessions
        .extend([older, latest, elsewhere].map(Into::into));
    // Lost before the host kept a record: the latest open conversation there.
    assert_eq!(interrupted_session(&w, "t1").unwrap().id, "latest");
    // The host's record wins, including that nothing but the shell was running.
    w.lost_agents.insert("t1".into(), Some("older".into()));
    assert_eq!(interrupted_session(&w, "t1").unwrap().id, "older");
    w.lost_agents.insert("t1".into(), None);
    assert!(interrupted_session(&w, "t1").is_none());
}
