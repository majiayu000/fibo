//! Codex child logs feed the same sidebar list as Claude's subagent metadata.
use super::*;
use crate::content::Official;
use fibo_core::content::{Subagent, Turn};
use serde_json::json;

fn event(at: u64, kind: &str) -> String {
    format!(
        "{}\n",
        json!({"timestamp": at, "type": "event_msg", "payload": {"type": kind}})
    )
}
fn seed(f: &Fixture, id: &str, parent: Option<&str>, at: u64) -> PathBuf {
    let path = f.0.join(format!("logs/{id}.jsonl"));
    let source = parent.map_or(json!("cli"), |p| {
        json!({"subagent": {"thread_spawn": {
            "parent_thread_id": p, "agent_path": format!("/root/{id}"), "depth": 1
        }}})
    });
    let header = json!({"timestamp": at, "type": "session_meta", "payload": {
        "id": id, "cwd": "/tmp", "source": source, "agent_nickname": id
    }});
    fs::write(&path, format!("{header}\n{}", event(at, "task_started"))).unwrap();
    path
}
fn append(i: &mut Index, path: &Path, at: u64, kind: &str) {
    fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(event(at, kind).as_bytes())
        .unwrap();
    i.update_many([path.to_owned()], at).unwrap();
}
fn list(i: &Index, path: &Path) -> Vec<Subagent> {
    i.card(path.to_str().unwrap()).unwrap().unwrap().subagents
}

#[test]
fn codex_children_refresh_sidebar_without_parent_output_and_survive_restart() {
    let f = Fixture::new();
    let now = fibo_core::content::now();
    let parent = seed(&f, "parent", None, now - 100);
    let child = seed(&f, "review", Some("parent"), now - 80);
    let other = seed(&f, "unrelated", None, now - 70);
    let mut i = f.index();
    // Child discovered first, including while its parent is not indexed yet.
    i.update_many([child.clone(), other, parent.clone()], 1)
        .unwrap();
    let subs = list(&i, &parent);
    assert_eq!(subs.len(), 1, "same cwd does not establish parenthood");
    assert_eq!(
        (subs[0].id.as_str(), subs[0].name.as_str()),
        ("review", "review")
    );
    assert_eq!(subs[0].started, now - 80);
    assert!(subs[0].running());
    append(&mut i, &parent, now - 60, "task_complete");
    assert!(
        list(&i, &parent)[0].running(),
        "parent stopping does not finish its child"
    );
    append(&mut i, &child, now - 40, "turn_aborted");
    let sub = &list(&i, &parent)[0];
    assert!(sub.stopped);
    assert_eq!(sub.ended, Some(now - 40));
    append(&mut i, &child, now - 30, "task_started");
    let sub = &list(&i, &parent)[0];
    assert!(sub.running() && !sub.stopped, "resumed child runs again");
    assert_eq!(sub.started, now - 30);
    append(&mut i, &child, now - 10, "task_complete");
    assert_eq!(list(&i, &parent)[0].ended, Some(now - 10));
    assert!(!list(&i, &parent)[0].stopped);
    assert_eq!(
        i.card(parent.to_str().unwrap()).unwrap().unwrap().turn,
        Turn::Completed
    );
    i.flush().unwrap();
    drop(i);
    let mut i = f.index();
    assert_eq!(list(&i, &parent)[0].ended, Some(now - 10));
    append(&mut i, &parent, now, "task_started");
    assert!(
        list(&i, &parent).is_empty(),
        "previous turn's finished children leave the list"
    );
}

#[test]
fn codex_children_keep_this_turns_old_completions_and_mark_stale_work_stopped() {
    let f = Fixture::new();
    let now = fibo_core::content::now();
    let parent = seed(&f, "parent", None, now - 3600);
    let done = seed(&f, "done", Some("parent"), now - 3500);
    let stale = seed(&f, "stale", Some("parent"), now - 3400);
    let mut i = f.index();
    i.update_many([parent.clone(), done.clone(), stale], 1)
        .unwrap();
    append(&mut i, &done, now - 3300, "task_complete");
    let subs = list(&i, &parent);
    assert_eq!(subs.len(), 2);
    assert_eq!(subs[0].id, "done");
    assert_eq!(subs[0].ended, Some(now - 3300));
    assert!(
        !subs[0].stopped,
        "completion remains visible beyond the freshness window"
    );
    assert_eq!(subs[1].id, "stale");
    assert!(
        subs[1].stopped && !subs[1].running(),
        "silent work is not reported as successful"
    );
}

#[test]
fn codex_children_count_each_waiting_child_and_keep_the_parent_question() {
    let f = Fixture::new();
    let now = fibo_core::content::now();
    let parent = seed(&f, "parent", None, now - 100);
    let a = seed(&f, "a", Some("parent"), now - 80);
    let b = seed(&f, "b", Some("parent"), now - 70);
    let mut i = f.index();
    i.update_many([parent.clone(), a.clone(), b.clone()], 1)
        .unwrap();
    append(&mut i, &parent, now - 60, "task_complete");
    for (n, child) in [a, b].iter().enumerate() {
        let ask = json!({"timestamp": now - 50 + n as u64, "type": "response_item", "payload": {
            "type": "function_call", "name": "request_user_input", "call_id": "q",
            "arguments": json!({"questions": [{"question": "是否继续？"}]}).to_string()
        }});
        fs::OpenOptions::new()
            .append(true)
            .open(child)
            .unwrap()
            .write_all(format!("{ask}\n").as_bytes())
            .unwrap();
        i.update_many([child.clone()], 3 + n as u64).unwrap();
    }
    let card = i.card(parent.to_str().unwrap()).unwrap().unwrap();
    assert_eq!(card.turn, Turn::Waiting);
    assert_eq!(card.background.unwrap().agents, 2);
    assert!(card.waiting.contains("是否继续？"));
    assert_eq!(card.subagents.len(), 2);
    assert!(card.subagents.iter().all(Subagent::running));
}

/// A child stuck on a dialog it will never leave: a command that needs approval.
fn child_needs_approval(i: &mut Index, child: &Path, at: u64) {
    let item = |payload: serde_json::Value| {
        format!(
            "{}\n",
            json!({"timestamp": at, "type": "response_item", "payload": payload})
        )
    };
    let lines = item(
        json!({"type": "function_call", "name": "exec_command", "call_id": "c1",
        "arguments": json!({"cmd": "npm test"}).to_string()}),
    ) + &item(json!({"type": "function_call_output", "call_id": "c1",
            "output": "Process exited with code 1: requires approval"}));
    fs::OpenOptions::new()
        .append(true)
        .open(child)
        .unwrap()
        .write_all(lines.as_bytes())
        .unwrap();
    i.update_many([child.to_owned()], at).unwrap();
}
/// As if the child's log went silent past `CHILD_FRESH` (15 minutes), too long to wait for.
fn age_links(i: &Index) {
    i.db.execute("UPDATE subagent_links SET updated=updated-1000", [])
        .unwrap();
}
fn poll(i: &Index, path: &str, status: Option<&Official>) -> bool {
    i.official(Agent::Codex, "parent", path, status).unwrap()
}
fn turn(i: &Index, path: &Path) -> Turn {
    i.card(path.to_str().unwrap()).unwrap().unwrap().turn
}

#[test]
fn child_wait_handoffs_keep_the_current_question_until_it_really_changes() {
    let f = Fixture::new();
    let now = fibo_core::content::now();
    let parent = seed(&f, "parent", None, now - 100);
    let a = seed(&f, "alpha", Some("parent"), now - 90);
    let b = seed(&f, "beta", Some("parent"), now - 80);
    let mut i = f.index();
    i.update_many([parent.clone(), a.clone(), b.clone()], 1)
        .unwrap();
    let key = parent.to_str().unwrap();
    child_needs_approval(&mut i, &a, now - 70);
    let first = i.card(key).unwrap().unwrap();
    assert!(first.waiting.contains("alpha"), "{}", first.waiting);
    append(&mut i, &parent, now - 65, "task_complete");
    child_needs_approval(&mut i, &b, now - 60);
    i.flush().unwrap();
    drop(i);
    let mut i = f.index();
    poll(&i, key, None);
    let still_first = i.card(key).unwrap().unwrap();
    assert_eq!(still_first.waiting, first.waiting);
    assert_eq!(still_first.active_wait(), first.active_wait());
    append(&mut i, &a, now - 50, "turn_aborted");
    let second = i.card(key).unwrap().unwrap();
    assert!(second.waiting.contains("beta"), "{}", second.waiting);
    assert_ne!(second.active_wait(), first.active_wait());
    assert!(!second.same_unanswered_wait(&first));
    // No intermediate parent snapshot, and the same child asks the same thing again.
    fs::OpenOptions::new()
        .append(true)
        .open(&b)
        .unwrap()
        .write_all(event(now - 40, "task_started").as_bytes())
        .unwrap();
    child_needs_approval(&mut i, &b, now - 40);
    let third = i.card(key).unwrap().unwrap();
    assert_eq!(third.waiting, second.waiting);
    assert_ne!(third.active_wait(), second.active_wait());
    poll(&i, key, None);
    assert_eq!(
        i.card(key).unwrap().unwrap().active_wait(),
        third.active_wait()
    );
    append(&mut i, &b, now - 30, "turn_aborted");
    assert_eq!(turn(&i, &parent), Turn::Completed);
}

#[test]
fn a_silent_child_stops_holding_a_completed_parent_at_the_next_official_poll() {
    let f = Fixture::new();
    let now = fibo_core::content::now();
    let parent = seed(&f, "parent", None, now - 100);
    let child = seed(&f, "review", Some("parent"), now - 80);
    let mut i = f.index();
    i.update_many([parent.clone(), child.clone()], 1).unwrap();
    child_needs_approval(&mut i, &child, now - 60);
    append(&mut i, &child, now - 50, "task_complete");
    append(&mut i, &parent, now - 40, "task_complete");
    assert_eq!(turn(&i, &parent), Turn::Waiting);
    let key = parent.to_str().unwrap();
    // The child may really be asking: the parent's Idle says nothing about it (#160).
    poll(&i, key, Some(&Official::Idle));
    assert_eq!(turn(&i, &parent), Turn::Waiting);
    // Neither log grows again, so only the poll can notice the child has gone silent.
    age_links(&i);
    poll(&i, key, Some(&Official::Idle));
    let card = i.card(key).unwrap().unwrap();
    assert_eq!(card.turn, Turn::Completed, "{:?}", card.waiting);
    assert!(card.waiting.is_empty());
    assert!(card.subagents.iter().all(|s| !s.running()));
}

#[test]
fn a_child_that_vanished_stops_holding_an_aborted_parent_at_the_next_official_poll() {
    let f = Fixture::new();
    let now = fibo_core::content::now();
    let parent = seed(&f, "parent", None, now - 100);
    let child = seed(&f, "review", Some("parent"), now - 80);
    let mut i = f.index();
    i.update_many([parent.clone(), child.clone()], 1).unwrap();
    append(&mut i, &parent, now - 70, "turn_aborted");
    assert_eq!(turn(&i, &parent), Turn::Interrupted);
    // The child's dialog is projected onto the parent again; the child then writes nothing.
    child_needs_approval(&mut i, &child, now - 60);
    assert_eq!(turn(&i, &parent), Turn::Waiting);
    age_links(&i);
    poll(&i, parent.to_str().unwrap(), Some(&Official::Idle));
    assert_eq!(turn(&i, &parent), Turn::Interrupted);
}

#[test]
fn a_parent_that_finished_before_its_childs_dialog_stays_finished() {
    let f = Fixture::new();
    let now = fibo_core::content::now();
    let parent = seed(&f, "parent", None, now - 100);
    let child = seed(&f, "review", Some("parent"), now - 80);
    let mut i = f.index();
    i.update_many([parent.clone(), child.clone()], 1).unwrap();
    append(&mut i, &parent, now - 70, "task_complete");
    child_needs_approval(&mut i, &child, now - 60);
    assert_eq!(turn(&i, &parent), Turn::Waiting);
    age_links(&i);
    poll(&i, parent.to_str().unwrap(), Some(&Official::Idle));
    assert_eq!(turn(&i, &parent), Turn::Completed);
}

#[test]
fn a_child_dialog_ends_on_a_poll_the_cli_cannot_answer_and_only_once_it_went_silent() {
    let f = Fixture::new();
    let now = fibo_core::content::now();
    let parent = seed(&f, "parent", None, now - 100);
    let child = seed(&f, "review", Some("parent"), now - 80);
    let mut i = f.index();
    i.update_many([parent.clone(), child.clone()], 1).unwrap();
    child_needs_approval(&mut i, &child, now - 60);
    let key = parent.to_str().unwrap();
    // A `--no-daemon` thread or a stopped daemon: no status, and the child is still fresh.
    assert!(poll(&i, key, None));
    assert_eq!(turn(&i, &parent), Turn::Waiting);
    age_links(&i);
    assert!(poll(&i, key, None));
    assert_eq!(turn(&i, &parent), Turn::Running, "back to the turn it held");
    // Nothing to recheck now; the poll leaves a session it has no answer for untouched.
    assert!(!poll(&i, key, None));
}

#[test]
fn an_official_answer_settles_a_running_parent_once_its_childs_dialog_is_over() {
    for (status, settled) in [
        (Official::Idle, Turn::Interrupted),
        (Official::Busy, Turn::Running),
    ] {
        let f = Fixture::new();
        let now = fibo_core::content::now();
        let parent = seed(&f, "parent", None, now - 100);
        let child = seed(&f, "review", Some("parent"), now - 80);
        let mut i = f.index();
        i.update_many([parent.clone(), child.clone()], 1).unwrap();
        child_needs_approval(&mut i, &child, now - 60);
        age_links(&i);
        poll(&i, parent.to_str().unwrap(), Some(&status));
        assert_eq!(turn(&i, &parent), settled, "{status:?}");
    }
    // The parent itself is asking: the old child's text must not stand for its question.
    let f = Fixture::new();
    let now = fibo_core::content::now();
    let parent = seed(&f, "parent", None, now - 100);
    let child = seed(&f, "review", Some("parent"), now - 80);
    let mut i = f.index();
    i.update_many([parent.clone(), child.clone()], 1).unwrap();
    child_needs_approval(&mut i, &child, now - 60);
    age_links(&i);
    let key = parent.to_str().unwrap();
    poll(&i, key, Some(&Official::Waiting("等待审批".into())));
    let card = i.card(key).unwrap().unwrap();
    assert_eq!(card.turn, Turn::Waiting);
    assert!(card.waiting.starts_with("等待审批"), "{}", card.waiting);
}

#[test]
fn deleting_a_child_log_ends_its_own_dialog_and_preserves_the_live_sibling() {
    let f = Fixture::new();
    let now = fibo_core::content::now();
    let parent = seed(&f, "parent", None, now - 100);
    let child = seed(&f, "review", Some("parent"), now - 80);
    let sibling = seed(&f, "sibling", Some("parent"), now - 80);
    let mut i = f.index();
    i.update_many([parent.clone(), child.clone(), sibling.clone()], 1)
        .unwrap();
    child_needs_approval(&mut i, &child, now - 60);
    assert_eq!(turn(&i, &parent), Turn::Waiting);

    i.flush().unwrap();
    fs::remove_file(&child).unwrap();
    i.db.execute_batch(
        "CREATE TRIGGER reject_parent BEFORE UPDATE ON session_content
         WHEN old.path LIKE '%parent.jsonl'
         BEGIN SELECT RAISE(ABORT, 'failed to save parent'); END;",
    )
    .unwrap();
    assert!(i.update_many([child.clone()], 2).is_err());
    assert_eq!(turn(&i, &parent), Turn::Waiting);
    assert!(i.card(child.to_str().unwrap()).unwrap().is_some());
    i.db.execute_batch("DROP TRIGGER reject_parent").unwrap();

    let touched = i.update_many([child.clone()], 2).unwrap();
    assert_eq!(touched[0].path, parent.to_str().unwrap());
    assert_eq!(turn(&i, &parent), Turn::Running);
    assert!(i.card(child.to_str().unwrap()).unwrap().is_none());
    assert!(i.card(sibling.to_str().unwrap()).unwrap().is_some());
    let restarted = f.index();
    let card = restarted.card(parent.to_str().unwrap()).unwrap().unwrap();
    assert_eq!(card.turn, Turn::Running);
    assert!(card.waiting.is_empty());
}

#[test]
fn quota_pace_indexes_children_once_and_resumes_after_a_host_restart() {
    use fibo_core::model::Workspace;
    use fibo_core::quota::{latest, pace::recent};

    let f = Fixture::new();
    let now = fibo_core::content::now();
    let write = |id: &str, parent: Option<&str>, at: u64, used: u16| {
        let path = f.0.join(format!("logs/{id}.jsonl"));
        let meta = json!({"type":"session_meta","payload":{
            "id":id,"cwd":"/repo","source":"cli","parent_thread_id":parent,
            "creator_account_id":"fixture-account"
        }});
        let ask = json!({"type":"event_msg","timestamp":at-1,"payload":{"type":"user_message","message":"Inspect the diff"}});
        let usage = json!({"type":"event_msg","timestamp":at,"payload":{
            "type":"token_count",
            "rate_limits":{"limit_id":"codex","secondary":{"window_minutes":10080,"resets_at":now + 86400,"used_percent":used}},
            "info":{"total_token_usage":{"total_tokens":50000},"last_token_usage":{
                "input_tokens":1000,"cached_input_tokens":990,"output_tokens":15,"reasoning_output_tokens":9
            }}
        }});
        fs::write(&path, format!("{meta}\n{ask}\n{usage}\n")).unwrap();
        (path, usage)
    };
    let (parent, _) = write("main", None, now - 1500, 2);
    let (child, mut repeated) = write("child", Some("main"), now - 180, 8);
    let mut index = f.index();
    index
        .update_many([child.clone(), parent.clone()], 1)
        .unwrap();
    index.flush().unwrap();
    drop(index);

    // A resumed thread echoes the previous usage with an old quota. No extra tokens.
    repeated["timestamp"] = json!(now - 70);
    repeated["payload"]["rate_limits"]["secondary"]["used_percent"] = json!(90);
    writeln!(
        fs::OpenOptions::new().append(true).open(&child).unwrap(),
        "{repeated}"
    )
    .unwrap();
    let mut index = f.index();
    index.update_many([child.clone()], 1).unwrap();
    let mut w = Workspace::default();
    for (id, path) in [("main", parent), ("child", child)] {
        let mut s = fibo_core::sample::every_state().agent_sessions.remove(0);
        s.id = format!("row-{id}");
        s.runtime = Agent::Codex;
        s.cli_session_id = id.into();
        let card = index.card(path.to_str().unwrap()).unwrap().unwrap();
        w.content.insert(s.id.clone(), card.into());
        w.agent_sessions.push(s);
    }
    let readings = latest(&w, &[], now);
    let p = recent(&w, Agent::Codex, &readings[0].1, now).unwrap();
    assert_eq!((p.from, p.to, p.tokens), (2, 8, 50));
    assert_eq!(p.leaders.len(), 1);
    assert_eq!(p.leaders[0].session.id, "row-main");
    assert_eq!(p.leaders[0].children, 1);
}
