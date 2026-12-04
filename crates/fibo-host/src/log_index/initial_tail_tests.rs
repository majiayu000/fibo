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
