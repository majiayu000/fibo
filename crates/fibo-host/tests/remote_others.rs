//! What a phone is told of conversations with no running terminal, and of an Agent it asked for
//! that never came up: through a real host, `fibo remote --stdio` and real processes.
#[path = "remote_v2/common.rs"]
mod common;
use common::*;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn executable(path: &Path, script: &str) {
    fibo_platform::test_program::write(path, script);
}

/// A login shell that finds `claude` in the test's own folder and nowhere else, so nothing of
/// the machine's is ever started.
fn shell_with(h: &Host, claude: &str) -> PathBuf {
    let bin = scratch(h, "bin");
    executable(&bin.join("claude"), claude);
    // By this name the host writes how the command ended (`shell::run_then_stay`).
    let shell = bin.join("sh");
    executable(
        &shell,
        &format!(
            "#!/bin/sh\nwhile [ \"$1\" = -l ] || [ \"$1\" = -i ]; do shift; done\nPATH={}:/usr/bin:/bin exec /bin/sh \"$@\"\n",
            bin.display()
        ),
    );
    shell
}

/// The list once `found` finds what it looks for in it.
fn wait(r: &mut Remote, what: &str, found: impl Fn(&Value) -> Option<Value>) -> Value {
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let list = r.ok(json!({ "op": "list" }));
        if let Some(v) = found(&list) {
            return v;
        }
        assert!(Instant::now() < until, "{what}: {list}");
        std::thread::sleep(Duration::from_millis(50));
    }
}
fn card(list: &Value, terminal: &str) -> Option<Value> {
    (list["terminals"].as_array().unwrap().iter())
        .find(|c| c["id"] == terminal)
        .cloned()
}
fn other(list: &Value, session: &str) -> Option<Value> {
    (list["others"].as_array().unwrap().iter())
        .find(|o| o["session"] == session)
        .cloned()
}

const ROWS: &[(&str, &str)] = &[("user", "Fix the login"), ("assistant", "Fixed.")];
fn rows(cwd: &Path) -> Vec<Value> {
    (ROWS.iter())
        .map(|(role, text)| {
            json!({ "type": role, "uuid": role, "cwd": cwd, "message": {
                "role": role, "stop_reason": "end_turn", "content": [{ "type": "text", "text": text }],
            }})
        })
        .collect()
}

#[test]
fn an_agent_that_fails_to_start_is_said_with_its_words() {
    let h = Host::start();
    let work = scratch(&h, "work");
    let shell = shell_with(&h, "#!/bin/sh\nexit 3\n");
    let mut r = Remote::open(&h, None, &[("SHELL", &shell)]);
    let opened =
        r.ok(json!({ "op": "open", "agent": "claude", "cwd": work, "prompt": "Fix the login" }));
    let terminal = opened["terminal"].as_str().unwrap().to_owned();
    let failed = wait(&mut r, "the failed start", |list| {
        let launch = card(list, &terminal)?["launch"].clone();
        (launch["state"] == "failed").then_some(launch)
    });
    assert_eq!(failed["prompt"], "Fix the login");
    assert!(
        failed["line"].as_str().unwrap().contains('3'),
        "says how it ended: {failed}"
    );
    assert!(
        h.workspace().agent_starts.is_empty(),
        "nothing left waiting for it"
    );
    assert_eq!(
        card(&r.ok(json!({ "op": "list" })), &terminal).unwrap()["agent"],
        Value::Null
    );
}

#[test]
fn a_codex_resume_that_fails_after_binding_says_why_on_its_own_card() {
    let h = Host::start();
    let work = scratch(&h, "work");
    h.codex("old", &work, &[], "sleep 60");
    let old = h.workspace().current_agent("old").unwrap().clone();
    let session = old.id;
    let shell = shell_with(&h, "#!/bin/sh\nexit 1\n");
    let gate = h.root.join("fail-resume");
    // Like a real Codex the process names its thread before the server accepts it.
    executable(
        &shell.with_file_name("codex"),
        &format!(
            r#"#!/bin/sh
exec "{}" -c '
while [ ! -e "{}" ]; do sleep 0.1; done
echo "private terminal output"
echo "Error: Failed to resume session from /private/rollout.jsonl: thread/resume failed during TUI bootstrap: thread/resume failed: Server is draining (code -32600), data: {{\"reason\":\"serverShuttingDown\",\"detail\":\"private\"}}"
exit 1' resume "{}"
"#,
            h.root.join("codex").display(),
            gate.display(),
            old.cli_session_id
        ),
    );
    let mut r = Remote::open(&h, None, &[("SHELL", &shell)]);
    h.call(fibo_core::protocol::Request::Stop { id: "old".into() })
        .unwrap();
    wait(&mut r, "the old Agent exits", |l| other(l, &session));
    let opened = r.ok(json!({"op":"open", "resume":session}));
    let terminal = opened["terminal"].as_str().unwrap();
    wait(&mut r, "the CLI bound before it failed", |l| {
        card(l, terminal).filter(|c| c["session"] == session)
    });
    assert!(!h.workspace().agent_starts.contains_key(terminal));
    fs::write(gate, "").unwrap();
    let ended = wait(&mut r, "the failed resume left its shell", |l| {
        card(l, terminal).filter(|c| c["launch"]["state"] == "failed")
    });
    let launch = &ended["launch"];
    assert_eq!(launch["session"], session, "{ended}");
    assert_eq!(launch["state"], "failed");
    let line = launch["line"].as_str().unwrap();
    assert!(line.contains("serverShuttingDown"), "{line}");
    assert!(!line.contains("private"), "{line}");
}

#[test]
fn a_conversation_whose_agent_left_is_listed_read_settled_and_goes_when_picked_up() {
    let h = Host::start();
    let work = scratch(&h, "work");
    h.claude("t1", &work, &rows(&work), "sleep 60");
    let session = h.workspace().current_agent("t1").unwrap().id.clone();
    let shell = shell_with(&h, "#!/bin/sh\nexec sleep 60\n");
    let mut r = Remote::open(&h, None, &[("SHELL", &shell)]);
    let first = r.ok(json!({ "op": "cards" }));
    assert_eq!(
        first["others_order"],
        json!([]),
        "it is a card while it runs"
    );
    h.call(fibo_core::protocol::Request::Stop { id: "t1".into() })
        .unwrap();
    let ended = wait(&mut r, "the ended conversation", |l| other(l, &session));
    assert_eq!(
        (&ended["kind"], &ended["resumable"]),
        (&json!("ended"), &json!(true))
    );
    assert_eq!(ended["title"], "Fix the login");
    assert!(!ended["detail"].as_str().unwrap().is_empty());

    // What changed since the first answer carries it, and takes the card away.
    let next = r.ok(json!({ "op": "cards", "since": first["rev"] }));
    assert_eq!(next["others_order"], json!([session]));
    assert_eq!(next["others_changed"][0]["session"], json!(session));
    assert_eq!(next["order"], json!([]));

    // Read by its session alone.
    let chat = r.ok(json!({ "op": "chat", "session": session }));
    assert_eq!(chat["messages"].as_array().unwrap().len(), 2, "{chat}");

    // A phone that may only look gets no version to settle it with, and may not.
    let mut view = Remote::open(&h, Some("view"), &[("SHELL", &shell)]);
    let seen = other(&view.ok(json!({ "op": "list" })), &session).unwrap();
    assert!(seen.get("outcome_seen").is_none() && seen.get("outcome_version").is_none());
    let settle = json!({ "op": "outcome", "session": session, "turn": ended["turn"],
        "seen": ended["outcome_seen"], "version": ended["outcome_version"], "next_outcome": "Completed" });
    view.error(settle.clone());
    r.ok(settle);
    wait(&mut r, "marked done", |l| {
        other(l, &session).filter(|o| o["outcome"] == "done")
    });

    // Its folder gone, `open` can only refuse: not offered.
    let moved = h.root.join("moved");
    fs::rename(&work, &moved).unwrap();
    wait(&mut r, "not resumable", |l| {
        other(l, &session).filter(|o| o["resumable"] == false)
    });
    r.error(json!({ "op": "open", "resume": session }));
    fs::rename(&moved, &work).unwrap();

    let opened = r.ok(json!({ "op": "open", "resume": session }));
    let terminal = opened["terminal"].as_str().unwrap();
    let list = r.ok(json!({ "op": "list" }));
    // On its way back: its terminal names it, and it cannot be started twice.
    assert_eq!(card(&list, terminal).unwrap()["launch"]["session"], session);
    assert!(other(&list, &session).is_none_or(|o| o["resumable"] == false));
}

/// Resuming a conversation Claude still runs in the background would fork a second copy of it.
#[test]
fn a_background_conversation_is_attached_to_not_forked() {
    let h = Host::start();
    let work = scratch(&h, "work");
    let log = h.claude("t1", &work, &rows(&work), "sleep 60");
    let cli_id = log.file_stem().unwrap().to_str().unwrap().to_owned();
    let session = h.workspace().current_agent("t1").unwrap().id.clone();
    let shell = shell_with(&h, "#!/bin/sh\nexec sleep 60\n");
    let mut r = Remote::open(&h, None, &[("SHELL", &shell)]);
    // Claude's own list of its live sessions, as the host asks for it.
    let live = json!([{ "kind": "background", "sessionId": cli_id, "id": "job-7" }]);
    executable(
        &h.root.join("claude-agents"),
        &format!("#!/bin/sh\necho '{live}'\n"),
    );
    fs::create_dir_all(h.root.join("logs/sessions")).unwrap();
    fs::write(h.root.join("logs/sessions/1.json"), "{}").unwrap();
    h.call(fibo_core::protocol::Request::Stop { id: "t1".into() })
        .unwrap();
    let found = wait(&mut r, "the background conversation", |l| {
        other(l, &session).filter(|o| o["kind"] == "background")
    });
    assert_eq!(found["resumable"], true);
    let opened = r.ok(json!({ "op": "open", "resume": session }));
    let w = h.workspace();
    let t = (w.terminals.iter())
        .find(|t| t.id == opened["terminal"])
        .unwrap();
    let command = t.argv.join(" ");
    assert!(
        command.contains("attach") && command.contains("job-7"),
        "{command}"
    );
    assert!(!command.contains("--resume"), "{command}");
}
