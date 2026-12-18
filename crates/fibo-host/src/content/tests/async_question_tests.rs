use super::*;

fn add_codex(p: &mut Parser, v: Value) {
    let n = p.records.len() as u64;
    p.add(
        Agent::Codex,
        &serde_json::to_vec(&v).unwrap(),
        Source {
            path: "codex-rollout".into(),
            inode: 1,
            offset: n * 1024,
        },
    );
}

fn fn_call(p: &mut Parser, id: &str, name: &str, args: Value) {
    add_codex(
        p,
        json!({
            "type": "response_item",
            "timestamp": "2026-11-25T10:00:00Z",
            "payload": {
                "type": "function_call",
                "call_id": id,
                "name": name,
                "arguments": args.to_string(),
            }
        }),
    );
}

fn fn_out(p: &mut Parser, id: &str, output: Value, exit_code: Option<i32>) {
    let mut payload = json!({
        "type": "function_call_output",
        "call_id": id,
        "output": output,
    });
    if let Some(code) = exit_code {
        payload["exit_code"] = json!(code);
    }
    add_codex(
        p,
        json!({
            "type": "response_item",
            "timestamp": "2026-11-25T10:00:01Z",
            "payload": payload,
        }),
    );
}

fn sample_question() -> Value {
    json!({
        "questions": [{
            "header": "颜色",
            "question": "选哪种颜色？",
            "options": [
                {"label": "红色"},
                {"label": "蓝色"},
                {"label": "绿色"}
            ]
        }]
    })
}

/// 2026-11-25 real-device finding (L76): new Codex sends a non-blocking
/// `request_user_input_async` (whose tool output returns immediately) and then calls
/// `clock.sleep` to wait for the reply. Neither the ack nor `clock.sleep` may clear Waiting.
#[test]
fn codex_request_user_input_async_followed_by_clock_sleep_stays_waiting() {
    let db = Connection::open_in_memory().unwrap();
    schema(&db).unwrap();
    let mut p = Parser::default();
    add_codex(
        &mut p,
        json!({"type":"event_msg","timestamp":"2026-11-25T10:00:00Z","payload":{"type":"task_started","turn_id":"t1"}}),
    );
    fn_call(&mut p, "q1", "request_user_input_async", sample_question());
    assert_eq!(p.card.turn, Turn::Waiting);
    assert_eq!(p.card.waiting, "【颜色】选哪种颜色？（红色 / 蓝色 / 绿色）");
    assert_eq!(p.card.choices, ["红色", "蓝色", "绿色"]);
    assert!(p.async_question);

    // Non-blocking tool immediately returns its delivery acknowledgement.
    fn_out(
        &mut p,
        "q1",
        json!("{\"status\":\"sent\",\"request_id\":\"r1\"}"),
        Some(0),
    );
    assert_eq!(p.card.turn, Turn::Waiting);
    assert_eq!(p.card.choices, ["红色", "蓝色", "绿色"]);

    // Codex immediately calls `clock.sleep` to wait up to 60s for the user.
    fn_call(&mut p, "s1", "clock.sleep", json!({"duration_ms": 60000}));
    assert_eq!(p.card.turn, Turn::Waiting);
    assert_eq!(p.card.choices, ["红色", "蓝色", "绿色"]);

    // Persisting and reloading mid-wait preserves async_question so sleep after restart still waits.
    save_state(&db, "/codex.jsonl", &p).unwrap();
    let mut p = load(&db, "/codex.jsonl").unwrap();
    assert!(p.async_question);
    assert_eq!(p.card.turn, Turn::Waiting);

    // First sleep times out and finishes (both function_call_output and Extension item_completed).
    fn_out(&mut p, "s1", json!("slept 60000ms"), Some(0));
    add_codex(
        &mut p,
        json!({
            "type": "event_msg",
            "timestamp": "2026-11-25T10:01:00Z",
            "payload": {
                "type": "item_completed",
                "item": {"type": "Extension", "id": "ex_sleep", "kind": "clock.sleep", "durationMs": 60000}
            }
        }),
    );
    assert_eq!(p.card.turn, Turn::Waiting);
    assert_eq!(p.card.choices, ["红色", "蓝色", "绿色"]);

    // User replies -> leaves Waiting cleanly and resumes Running.
    add_codex(
        &mut p,
        json!({
            "type": "event_msg",
            "timestamp": "2026-11-25T10:01:05Z",
            "payload": {
                "type": "user_message",
                "message": "<send_user_message_question_reply>[{\"question\":\"选哪种颜色？\",\"answer\":\"蓝色\"}]</send_user_message_question_reply>"
            }
        }),
    );
    assert_eq!(p.card.turn, Turn::Running);
    assert!(!p.async_question);
    assert!(p.card.waiting.is_empty());
    assert!(p.card.choices.is_empty());
}

#[test]
fn codex_async_question_event_and_all_exit_paths_leave_waiting_cleanly() {
    // 1. event_msg `request_user_input_async` + clock.sleep -> interrupted by turn_aborted.
    let mut p = Parser::default();
    add_codex(
        &mut p,
        json!({
            "type": "event_msg",
            "timestamp": "2026-11-25T10:00:00Z",
            "payload": {
                "type": "request_user_input_async",
                "questions": sample_question()["questions"]
            }
        }),
    );
    assert_eq!(p.card.turn, Turn::Waiting);
    assert_eq!(p.card.choices, ["红色", "蓝色", "绿色"]);
    assert_eq!(p.card.unknown_records, 0);
    fn_call(
        &mut p,
        "s1",
        "functions.clock.sleep",
        json!({"duration_ms": 60000}),
    );
    assert_eq!(p.card.turn, Turn::Waiting);
    add_codex(
        &mut p,
        json!({"type":"event_msg","timestamp":"2026-11-25T10:00:10Z","payload":{"type":"turn_aborted"}}),
    );
    assert_eq!(p.card.turn, Turn::Interrupted);
    assert!(!p.async_question);
    assert!(p.card.waiting.is_empty() && p.card.choices.is_empty());

    // 2. Turn completes after timeout without reply -> leaves Waiting into Completed.
    let mut p = Parser::default();
    fn_call(&mut p, "q1", "request_user_input_async", sample_question());
    fn_out(&mut p, "q1", json!("ok"), None);
    fn_call(&mut p, "s1", "clock.sleep", json!({"duration_ms": 60000}));
    fn_out(&mut p, "s1", json!("ok"), Some(0));
    assert_eq!(p.card.turn, Turn::Waiting);
    add_codex(
        &mut p,
        json!({"type":"event_msg","timestamp":"2026-11-25T10:01:05Z","payload":{"type":"task_complete","last_agent_message":"等你回复后继续"}}),
    );
    assert_eq!(p.card.turn, Turn::Completed);
    assert!(!p.async_question);
    assert!(p.card.waiting.is_empty() && p.card.choices.is_empty());

    // 3. Codex resumes real work (non-sleep tool) after async wait -> Running.
    let mut p = Parser::default();
    fn_call(&mut p, "q1", "request_user_input_async", sample_question());
    fn_out(&mut p, "q1", json!("ok"), None);
    fn_call(&mut p, "s1", "clock.sleep", json!({"duration_ms": 60000}));
    fn_out(&mut p, "s1", json!("ok"), Some(0));
    fn_call(&mut p, "c1", "exec_command", json!({"cmd": "echo hi"}));
    assert_eq!(p.card.turn, Turn::Running);
    assert!(!p.async_question);
    assert!(p.card.waiting.is_empty() && p.card.choices.is_empty());

    // 4. Failed request_user_input_async leaves Waiting immediately.
    let mut p = Parser::default();
    fn_call(&mut p, "q1", "request_user_input_async", sample_question());
    assert_eq!(p.card.turn, Turn::Waiting);
    fn_out(&mut p, "q1", json!("failed"), Some(1));
    assert_eq!(p.card.turn, Turn::Running);
    assert!(!p.async_question);
    assert!(p.card.waiting.is_empty() && p.card.choices.is_empty());

    // 5. Synchronous request_user_input still leaves Waiting on its own output.
    let mut p = Parser::default();
    fn_call(&mut p, "q1", "request_user_input", sample_question());
    assert_eq!(p.card.turn, Turn::Waiting);
    assert!(!p.async_question);
    fn_out(&mut p, "q1", json!("{\"answer\":\"蓝色\"}"), None);
    assert_eq!(p.card.turn, Turn::Running);
    assert!(p.card.waiting.is_empty() && p.card.choices.is_empty());
}

#[test]
fn codex_queued_question_survives_code_mode_and_namespaced_sleep_until_answered() {
    let mut p = Parser::default();
    fn_call(
        &mut p,
        "q",
        "request_user_input_async",
        json!({
            "questions": [{"title": "2) Which shape?", "options": ["Circle", "Star", "Triangle"]}]
        }),
    );
    fn_out(&mut p, "q", json!("{\"accepted\":true}"), None);
    for payload in [
        json!({"type":"custom_tool_call", "name":"exec", "call_id":"helper","input":"text(ALL_TOOLS.length)"}),
        json!({"type":"custom_tool_call_output","call_id":"helper","output":[{"type":"input_text","text":"ok"}]}),
        json!({"type":"function_call","namespace":"clock","name":"sleep","call_id":"s","arguments":"{}"}),
        json!({"type":"function_call_output","call_id":"s","output":"Slept","exit_code":0}),
    ] {
        add_codex(
            &mut p,
            json!({"type":"response_item","timestamp":"2026-12-19T01:00:00Z","payload":payload}),
        );
        assert_eq!(p.card.turn, Turn::Waiting, "{payload}");
        assert_eq!(p.card.choices, ["Circle", "Star", "Triangle"]);
        assert!(p.card.waiting.starts_with("2) Which shape?"));
    }
    add_codex(
        &mut p,
        json!({"type":"response_item","timestamp":"2026-12-19T01:00:01Z","payload":{
            "type":"message","role":"user","content":[{"type":"input_text","text":"<send_user_message_question_reply>[{\"answer\":\"Star\",\"question\":\"2) Which shape?\"}]</send_user_message_question_reply>"}]
        }}),
    );
    assert_eq!(p.card.turn, Turn::Running);
    assert!(p.card.choices.is_empty());
}
