use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn a_listed_detached_claude_question_reaches_the_workspace_without_a_pane() {
    let h = Host::start();
    let [id] = ids();
    let logs = h.root.join("logs/claude");
    let registry = h.root.join("logs/sessions");
    fs::create_dir_all(&logs).unwrap();
    fs::create_dir_all(&registry).unwrap();
    let transcript = logs.join(format!("{id}.jsonl"));
    let prompt = serde_json::json!({
        "type":"user", "sessionId":id, "uuid":"u1", "cwd":"/work",
        "entrypoint":"cli", "userType":"external",
        "timestamp":fibo_core::content::now(), "message":{"content":"Review this draft"}
    });
    fs::write(&transcript, format!("{prompt}\n")).unwrap();

    let listing = serde_json::json!([{"kind":"background", "sessionId":id, "id":"fixture"}]);
    let program = h.root.join("claude-agents");
    fs::write(
        &program,
        format!("#!/bin/sh\nprintf '%s\\n' '{}'\n", listing),
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(registry.join("fixture.json"), "{}").unwrap();
    wait_for(&h, "detached background session was not indexed", |w| {
        w.agent_sessions
            .iter()
            .any(|s| s.cli_session_id == id && w.background_job(s).is_some())
    });

    let hook = Request::Hook {
        runtime: Agent::Claude,
        pid: std::process::id(),
        cli_session_id: id.clone(),
        transcript: transcript.to_string_lossy().into_owned(),
        ended: false,
        event: Some("PermissionRequest".into()),
        facts: HookFacts {
            question: Some(("Which draft?".into(), vec!["Short".into(), "Long".into()])),
            ..Default::default()
        },
        terminal: None,
        cwd: "/work".into(),
        token: None,
    };
    assert!(matches!(h.call(hook).unwrap(), Reply::Ok));
    let w = h.workspace();
    let s = w
        .agent_sessions
        .iter()
        .find(|s| s.cli_session_id == id)
        .unwrap();
    assert!(!s.current);
    assert_eq!(s.terminal, None);
    assert!(fibo_core::status::asks_for_you(
        &w,
        s,
        fibo_core::content::now()
    ));
    assert_eq!(w.content[&s.id].waiting, "Which draft?");
}
