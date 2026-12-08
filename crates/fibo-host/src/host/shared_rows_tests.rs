//! A commit copies and saves only the sessions it wrote (#537): every other row stays the
//! allocation the previous workspace held, so a log line costs the same with 7000 old
//! sessions kept as with none.
use super::tests::{fixture, session};
use super::*;
use fibo_core::model::SharedRow;

fn with_sessions(host: &mut Host, n: usize) {
    let now = fibo_core::content::now();
    let mut next = host.workspace.clone();
    for i in 0..n {
        next.agent_sessions
            .push(session(&format!("s{i}"), now - i as u64, None, false).into());
    }
    host.commit(next).unwrap();
}

#[test]
fn a_log_line_copies_only_its_own_session() {
    let (mut host, root) = fixture();
    with_sessions(&mut host, 200);
    let before = host.workspace.agent_sessions.clone();
    let mut next = host.workspace.clone();
    let mut seen = AgentSession::clone(&next.agent_sessions[7]);
    seen.updated += 60;
    next.observe_agent(seen).unwrap();
    host.commit(next).unwrap();

    let after = &host.workspace.agent_sessions;
    assert_eq!(after.len(), before.len());
    let copied: Vec<_> = (before.iter().zip(after))
        .filter(|(b, a)| !SharedRow::same(b, a))
        .map(|(_, a)| a.id.as_str())
        .collect();
    assert_eq!(copied, ["s7"], "rows the commit did not write were copied");
    assert_eq!(after[7].updated, before[7].updated + 60);
    drop(host);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_session_written_after_rows_moved_is_still_saved() {
    let (mut host, root) = fixture();
    with_sessions(&mut host, 10);
    let mut next = host.workspace.clone();
    // Every row after the first moves up one place, so none sits where it was.
    next.agent_sessions.remove(0);
    let at = next
        .agent_sessions
        .iter()
        .position(|s| s.id == "s5")
        .unwrap();
    next.agent_sessions[at].name = "renamed after a move".into();
    host.commit(next).unwrap();
    drop(host);

    let (_, stored) = crate::store::Store::open(&root).unwrap();
    let s5 = stored.agent_sessions.iter().find(|s| s.id == "s5").unwrap();
    assert_eq!(s5.name, "renamed after a move");
    fs::remove_dir_all(root).unwrap();
}
