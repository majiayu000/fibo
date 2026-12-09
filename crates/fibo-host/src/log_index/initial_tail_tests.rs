use super::*;

fn long_claude_reply(f: &Fixture) -> (PathBuf, u64, String) {
    let path = f.0.join("logs/long-claude-reply.jsonl");
    let ask = |id: &str, text: &str| {
        serde_json::json!({
            "type": "user", "uuid": id, "sessionId": "long-claude-reply",
            "cwd": "/repo", "entrypoint": "cli", "userType": "external",
            "message": { "content": text },
        })
    };
    let first = ask("first", "请看第一版方案");
    let latest = ask("latest", "我是说 你开新的pr");
    let reply = serde_json::json!({
        "type": "assistant",
        "message": { "model": "claude-opus-5-5", "content": [{ "type": "text", "text": "处理中" }] },
    });
    let prefix = format!("{first}\n{reply}\n");
    let ending = "{\"type\":\"system\",\"subtype\":\"turn_duration\"}\n";
    // Cut the tail partway through the latest prompt, also exercising that boundary.
    let output = format!("{reply}\n").repeat(800);
    let filler = " ".repeat(128 * 1024 - output.len() - ending.len() - 5);
    fs::write(
        &path,
        format!("{prefix}{latest}\n{filler}\n{output}{ending}"),
    )
    .unwrap();
    (
        path,
        prefix.len() as u64,
        ask("next", "再看下一版").to_string(),
    )
}

#[test]
fn initial_claude_tail_pins_the_prompt_before_a_long_completed_reply() {
    let f = Fixture::new();
    let (path, latest_offset, next) = long_claude_reply(&f);
    let mut index = f.index();
    index.update(Agent::Claude, &path, true).unwrap();
    drop(index);
    let mut index = f.index();
    let path_str = path.to_str().unwrap();
    let card = index.card(path_str).unwrap().unwrap();
    assert!(card.partial_history);
    assert_eq!(card.title, "请看第一版方案");
    assert_eq!(card.turn, fibo_core::content::Turn::Completed);
    let latest = card.asks.last().unwrap();
    assert_eq!(latest.text, "我是说 你开新的pr");
    assert_eq!(latest.source.offset, latest_offset);

    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(format!("{next}\n").as_bytes())
        .unwrap();
    index.update(Agent::Claude, &path, false).unwrap();
    let card = index.card(path_str).unwrap().unwrap();
    assert_eq!(card.asks.last().unwrap().text, "再看下一版");
}

#[test]
fn upgrading_a_saved_index_recovers_the_prompt_without_rebuilding_chat_history() {
    let f = Fixture::new();
    let (path, latest_offset, _) = long_claude_reply(&f);
    let path_str = path.to_str().unwrap();
    let mut index = f.index();
    index.update(Agent::Claude, &path, true).unwrap();
    // Model the old session card: its first question and tail records are saved, but
    // it never looked back for the latest question. The log has not grown since.
    index
        .db
        .execute(
            "UPDATE session_content SET projection=json_remove(projection,'$.asks[1]'),
         parser=json_remove(json_set(parser,'$._rules',20),'$.card.asks[1]')
         WHERE path=?1",
            [path_str],
        )
        .unwrap();
    let before = index.card(path_str).unwrap().unwrap();
    assert_eq!(before.asks.len(), 1);
    let generation = index.chat_generation(path_str).unwrap();
    let records = |index: &Index| -> i64 {
        index
            .db
            .query_row(
                "SELECT count(*) FROM session_records WHERE path=?1",
                [path_str],
                |r| r.get(0),
            )
            .unwrap()
    };
    let before_count = records(&index);
    drop(index);

    let mut index = f.index();
    index.bootstrap().unwrap();
    let mut repaired = index.card(path_str).unwrap().unwrap();
    let latest = repaired.asks.pop().unwrap();
    assert_eq!(latest.text, "我是说 你开新的pr");
    assert_eq!(latest.source.offset, latest_offset);
    assert_eq!(repaired, before, "only the prompt projection changes");
    assert_eq!(index.chat_generation(path_str).unwrap(), generation);
    assert_eq!(records(&index), before_count);
    index.counts = IoCounts::default();
    index.bootstrap().unwrap();
    assert_eq!(index.counts.opens, 0, "recovery is applied once");
}

/// A new Claude's first turn as v0.1.6 RC2 `st.new` saw it (`fibo run claude "echo walk"`
/// after the trust prompt): startup metadata, the prompt and its attachments, then
/// request blobs that pass 128 KiB within a second. `between` goes before the blobs.
fn first_claude_turn(f: &Fixture, between: &[String]) -> PathBuf {
    let path = f.0.join("logs/first-claude-turn.jsonl");
    let meta = |ty: &str| serde_json::json!({"type": ty, "sessionId": "first"}).to_string();
    let attachment = |kind: &str| {
        serde_json::json!({
            "type": "attachment", "sessionId": "first", "cwd": "/repo",
            "timestamp": "2026-12-08T06:44:41.600Z", "attachment": {"type": kind},
        })
        .to_string()
    };
    let prompt = serde_json::json!({
        "type": "user", "uuid": "u1", "sessionId": "first", "cwd": "/repo",
        "entrypoint": "cli", "userType": "external",
        "timestamp": "2026-12-08T06:44:41.600Z", "message": {"role": "user", "content": "echo walk"},
    });
    let blob = serde_json::json!({
        "type": "api-request-blob", "sessionId": "first",
        "content": [{"type": "text", "text": "x".repeat(150 * 1024)}],
    });
    let mut lines = vec![
        meta("last-prompt"),
        meta("permission-mode"),
        attachment("hook_success"),
        prompt.to_string(),
        attachment("skill_listing"),
        attachment("auto_mode"),
    ];
    lines.extend_from_slice(between);
    lines.extend([blob.to_string(), meta("api-request")]);
    fs::write(&path, format!("{}\n", lines.join("\n"))).unwrap();
    path
}

fn append(path: &Path, line: serde_json::Value) {
    fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(format!("{line}\n").as_bytes())
        .unwrap();
}

#[test]
fn a_new_claude_first_read_after_its_request_blobs_is_running_not_finished() {
    use fibo_core::content::Turn;
    let f = Fixture::new();
    let path = first_claude_turn(&f, &[]);
    let path_str = path.to_str().unwrap();
    let mut index = f.index();
    index.update(Agent::Claude, &path, true).unwrap();
    let card = index.card(path_str).unwrap().unwrap();
    assert!(card.partial_history, "the prompt is outside the tail");
    assert_eq!(card.asks.last().unwrap().text, "echo walk");
    // Unknown with a prompt reads 等你验收: `done` fired before the turn's `started`.
    assert_eq!(card.turn, Turn::Running);

    append(
        &path,
        serde_json::json!({
            "type": "assistant", "sessionId": "first", "timestamp": "2026-12-08T06:44:45.000Z",
            "message": {"model": "claude-opus-5-5", "stop_reason": "end_turn",
                        "content": [{"type": "text", "text": "walk"}]},
        }),
    );
    index.update(Agent::Claude, &path, false).unwrap();
    let card = index.card(path_str).unwrap().unwrap();
    assert_eq!(card.turn, Turn::Completed);
}

#[test]
fn a_first_read_keeps_a_turn_that_ended_before_the_tail_ended() {
    let f = Fixture::new();
    let ended = serde_json::json!({
        "type": "system", "subtype": "turn_duration", "sessionId": "first",
        "timestamp": "2026-12-08T06:44:45.000Z",
    });
    let path = first_claude_turn(&f, &[ended.to_string()]);
    let mut index = f.index();
    index.update(Agent::Claude, &path, true).unwrap();
    let card = index.card(path.to_str().unwrap()).unwrap().unwrap();
    assert_eq!(card.turn, fibo_core::content::Turn::Completed);
}
