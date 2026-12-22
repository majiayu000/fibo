use super::*;

fn long_claude_reply(f: &Fixture) -> (PathBuf, u64, String) {
    let path = f.0.join("logs/long-claude-reply.jsonl");
    let ask = |id: &str, at: u64, text: &str| {
        serde_json::json!({
            "type": "user", "uuid": id, "timestamp": at, "sessionId": "long-claude-reply",
            "cwd": "/repo", "entrypoint": "cli", "userType": "external",
            "message": { "content": text },
        })
    };
    let first = ask("first", 100, "请看第一版方案");
    let latest = ask("latest", 200, "我是说 你开新的pr");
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
        ask("next", 201, "再看下一版").to_string(),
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
    // A different key reopens a session the user already marked complete.
    assert_eq!(card.turn_key, "latest");
    assert_eq!(card.turn_started, 200);
    assert_eq!(card.turn_start_source.as_ref(), Some(&latest.source));

    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(format!("{next}\n").as_bytes())
        .unwrap();
    index.update(Agent::Claude, &path, false).unwrap();
    let card = index.card(path_str).unwrap().unwrap();
    assert_eq!(card.asks.last().unwrap().text, "再看下一版");
    assert_eq!(card.turn_key, "next");
}

#[test]
fn upgrading_a_saved_index_recovers_the_prompt() {
    let f = Fixture::new();
    let (path, latest_offset, _) = long_claude_reply(&f);
    let path_str = path.to_str().unwrap();
    let mut index = f.index();
    index.update(Agent::Claude, &path, true).unwrap();
    // Model the old session card: its first question and tail records are saved, but
    // it never looked back for the latest question. The log has not grown since. Rules 22
    // rebuild every older card, so this one is read again rather than patched in place.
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
    drop(index);

    let mut index = f.index();
    index.bootstrap().unwrap();
    let mut repaired = index.card(path_str).unwrap().unwrap();
    let latest = repaired.asks.pop().unwrap();
    assert_eq!(latest.text, "我是说 你开新的pr");
    assert_eq!(latest.source.offset, latest_offset);
    index.counts = IoCounts::default();
    index.bootstrap().unwrap();
    assert_eq!(index.counts.opens, 0, "recovery is applied once");
}

#[test]
fn rebuilding_a_long_reply_keeps_the_decision_until_a_real_new_turn() {
    use crate::store::Store;
    use fibo_core::model::Outcome;

    // v23 could record either the actual turn (live), a hook, or the first
    // prompt (already reindexed). The last reply was accepted in all three.
    for (seen, started) in [("latest", 200), ("200:123456", 200), ("first", 100)] {
        let f = Fixture::new();
        let (path, _, next) = long_claude_reply(&f);
        let key = path.to_str().unwrap();
        let (mut store, before) = Store::open(&f.0).unwrap();
        let mut index = f.index();
        let t = index.update(Agent::Claude, &path, false).unwrap().unwrap();
        let mut w = before.clone();
        let pos = w.append_unbound_agent(crate::recognition::observation(&t, None));
        let id = w.agent_sessions[pos].id.clone();
        index
            .db
            .execute(
                "UPDATE session_content SET parser=json_set(parser,'$._rules',23),
                 projection=json_set(projection,'$.turn_key',?1,'$.turn_started',?2)",
                rusqlite::params![seen, started],
            )
            .unwrap();
        let card = index.card(key).unwrap().unwrap();
        assert_eq!(card.turn_key, seen);
        w.content.insert(id.clone(), card.into());
        w.change_outcome(&id, Outcome::Completed, 201, "accepted")
            .unwrap();
        store.save(&before, &w).unwrap();
        drop((index, store));

        let (store, mut w) = Store::open(&f.0).unwrap();
        let mut index = f.index();
        index.bootstrap().unwrap();
        let card = index.card(key).unwrap().unwrap();
        assert_eq!(card.turn_key, "latest");
        assert_eq!(
            card.turn_key_before_recovery,
            if seen == "latest" { "" } else { seen }
        );
        store.reopen_for_turn(&mut w, pos, &card).unwrap();
        assert_eq!(w.agent_sessions[pos].outcome, Outcome::Completed, "{seen}");
        assert_eq!(w.outcome_history.len(), 1);

        // A new prompt in the very second of acceptance still reopens it,
        // even when the host was away for its whole reply.
        append(&path, serde_json::from_str(&next).unwrap());
        index.update(Agent::Claude, &path, false).unwrap();
        let appended = index.card(key).unwrap().unwrap();
        assert_eq!(appended.turn_key, "next");
        assert!(appended.turn_key_before_recovery.is_empty());
        let fresh = Fixture::new();
        let mut index = fresh.index();
        append(
            &path,
            serde_json::json!({"type":"api-request-blob", "data":"x".repeat(150*1024)}),
        );
        append(
            &path,
            serde_json::json!({"type":"system","subtype":"turn_duration"}),
        );
        index.update(Agent::Claude, &path, true).unwrap();
        let card = index.card(key).unwrap().unwrap();
        assert_eq!(card.turn_key, "next");
        assert_eq!(card.turn_started, 201);
        store.reopen_for_turn(&mut w, pos, &card).unwrap();
        assert_eq!(w.agent_sessions[pos].outcome, Outcome::Open);
        assert_eq!(w.outcome_history.len(), 2);
    }
}

#[test]
fn completing_a_stale_view_does_not_accept_a_later_long_reply() {
    use crate::store::Store;
    use fibo_core::model::Outcome;

    let f = Fixture::new();
    let (path, _, _) = long_claude_reply(&f);
    let key = path.to_str().unwrap();
    let (mut store, before) = Store::open(&f.0).unwrap();
    let mut index = f.index();
    // The window still shows the first turn when the index commits the second.
    let body = fs::read(&path).unwrap();
    let first = body.split_inclusive(|&b| b == b'\n').next().unwrap();
    fs::write(&path, first).unwrap();
    let t = index.update(Agent::Claude, &path, false).unwrap().unwrap();
    let mut w = before.clone();
    let pos = w.append_unbound_agent(crate::recognition::observation(&t, None));
    let id = w.agent_sessions[pos].id.clone();
    let first = index.card(key).unwrap().unwrap();
    assert_eq!(first.turn_key, "first");
    w.content.insert(id.clone(), first.into());
    fs::write(&path, body).unwrap();
    index
        .db
        .execute(
            "UPDATE session_content SET parser=json_set(parser,'$._rules',23)",
            [],
        )
        .unwrap();
    index.bootstrap().unwrap();
    let latest = index.card(key).unwrap().unwrap();
    assert_eq!(latest.turn_key, "latest");
    assert!(latest.turn_start_source.as_ref().unwrap().offset < latest.from_offset);
    w.change_outcome(&id, Outcome::Completed, 201, "accepted")
        .unwrap();
    store.save(&before, &w).unwrap();
    drop((index, store));

    // Restart after the index write, before the workspace picked it up.
    let (store, mut w) = Store::open(&f.0).unwrap();
    let index = f.index();
    let current = index.card(key).unwrap().unwrap();
    w.content.insert(id, current.clone().into());
    store.reopen_for_turn(&mut w, pos, &current).unwrap();
    assert_eq!(w.agent_sessions[pos].outcome, Outcome::Open);
    assert_eq!(w.outcome_history.len(), 2);
}

#[test]
fn codex_start_and_prompt_on_opposite_sides_of_the_tail() {
    use fibo_core::content::Turn;
    let event = |payload| serde_json::json!({"type":"event_msg","timestamp":100,"payload":payload});
    let start = |id: &str| event(serde_json::json!({"type":"task_started","turn_id":id}));
    let ask = |text: &str| event(serde_json::json!({"type":"user_message","message":text}));
    for start_in_tail in [true, false] {
        let f = Fixture::new();
        let path = f.0.join("logs/two-turns.jsonl");
        fs::write(&path, line("two-turns")).unwrap();
        append(&path, start("previous"));
        append(&path, ask("previous question"));
        if !start_in_tail {
            append(&path, start("current"));
        }
        append(
            &path,
            serde_json::json!({"type":"padding","text":"x".repeat(150 * 1024)}),
        );
        if start_in_tail {
            // The earlier question must not take over the new turn.
            append(&path, start("current"));
        } else {
            append(&path, ask("current question"));
            append(
                &path,
                event(serde_json::json!({"type":"task_complete","turn_id":"current"})),
            );
        }
        let mut index = f.index();
        index.update(Agent::Codex, &path, true).unwrap();
        let card = index.card(path.to_str().unwrap()).unwrap().unwrap();
        assert_eq!(card.turn_key, "current");
        if start_in_tail {
            assert_eq!(card.turn, Turn::Running);
        } else {
            assert_eq!(card.turn, Turn::Completed);
            assert_eq!(card.asks.last().unwrap().text, "current question");
        }
    }
}

#[test]
fn the_prefix_is_not_a_new_turn_when_the_start_is_out_of_reach() {
    let f = Fixture::new();
    let (path, _, _) = long_claude_reply(&f);
    let mut file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.seek(SeekFrom::Start(9 * 1024 * 1024)).unwrap();
    writeln!(file).unwrap();
    append(
        &path,
        serde_json::json!({"type":"system","subtype":"turn_duration"}),
    );
    let mut index = f.index();
    index.update(Agent::Claude, &path, true).unwrap();
    let card = index.card(path.to_str().unwrap()).unwrap().unwrap();
    assert_eq!(card.turn, fibo_core::content::Turn::Completed);
    assert!(!card.title.is_empty());
    assert!(card.turn_key.is_empty());
    assert!(card.turn_start_source.is_none());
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
    let end = crate::content::seconds(&ended["timestamp"]);
    assert_eq!(card.signal_at, end);
    assert_eq!(card.updated, end);
}

#[test]
fn a_later_stop_without_an_intervening_prompt_is_the_recorded_end() {
    let mut parser = crate::content::Parser::default();
    for at in [1_798_000_000, 1_798_003_600] {
        let stop = serde_json::json!({
            "type": "system", "subtype": "turn_duration", "sessionId": "first", "timestamp": at
        });
        parser.add(
            Agent::Claude,
            stop.to_string().as_bytes(),
            Default::default(),
        );
        assert_eq!(parser.card.signal_at, at);
    }
    parser.hook(
        "Stop",
        &Default::default(),
        1_798_003_700,
        Default::default(),
    );
    assert_eq!(parser.card.signal_at, 1_798_003_700);
    assert_eq!(parser.card.signal, "Hook");
}

#[test]
fn a_saved_end_uses_the_last_matching_turn_in_the_current_file() {
    let f = Fixture::new();
    let path = first_claude_turn(&f, &[]);
    let key = path.to_str().unwrap();
    let mut index = f.index();
    let end = 1_798_000_000u64;
    append(
        &path,
        serde_json::json!({
            "type":"system", "subtype":"turn_duration", "sessionId":"first", "timestamp":end
        }),
    );
    index.update(Agent::Claude, &path, false).unwrap();
    // A previous build restored the state but left the prefix's time in the card.
    // The start and the stale signal can even be equal.
    index
        .db
        .execute(
            "UPDATE session_content SET projection=json_set(projection,
            '$.signal_at',json_extract(projection,'$.turn_started'),
            '$.updated',json_extract(projection,'$.turn_started')) WHERE path=?1",
            [key],
        )
        .unwrap();
    index.db.execute(
        "INSERT INTO session_records VALUES(?1,9999999999,100,0,1999999999,'turn','Completed','',NULL)",
        [key],
    ).unwrap();
    drop(index);
    let index = f.index();
    let card = index.card(key).unwrap().unwrap();
    assert_eq!(card.signal_at, end);
    assert_eq!(
        crate::content::load(&index.db, key).unwrap().card.signal_at,
        end
    );
    // A more recent request makes the previous end ineligible.
    index.db.execute(
        "UPDATE session_content SET projection=json_set(projection,'$.turn_started',?2) WHERE path=?1",
        params![key, (end + 1) as i64],
    ).unwrap();
    assert_ne!(index.card(key).unwrap().unwrap().signal_at, end);
}

#[test]
fn a_rebuild_keeps_the_shells_a_stop_listed_until_the_next_turn() {
    use fibo_core::content::Turn;
    let f = Fixture::new();
    let (path, _, next) = long_claude_reply(&f);
    let key = path.to_str().unwrap();
    let mut index = f.index();
    index.update(Agent::Claude, &path, false).unwrap();
    assert_eq!(index.card(key).unwrap().unwrap().turn, Turn::Completed);
    // Its Stop hook listed a shell still running; only the saved state knows. Then the
    // rules changed, so the next start rebuilds the card from the log.
    let background = serde_json::json!({"agents": 0, "shells": 1, "monitors": 0, "crons": 0});
    let shells = serde_json::json!([{"id": "b1", "description": "等 8 个测试 Run"}]);
    index
        .db
        .execute(
            "UPDATE session_content SET
             parser=json_set(parser,'$._rules',24,'$.card.background',json(?1),'$.card.shells',json(?2)),
             projection=json_set(projection,'$.background',json(?1),'$.shells',json(?2))
             WHERE path=?3",
            rusqlite::params![background.to_string(), shells.to_string(), key],
        )
        .unwrap();
    drop(index);

    let mut index = f.index();
    index.bootstrap().unwrap();
    let card = index.card(key).unwrap().unwrap();
    assert_eq!(card.turn, Turn::Completed);
    assert_eq!(
        card.background.map(|b| b.shells),
        Some(1),
        "the rebuild kept it"
    );
    assert_eq!(card.shells[0].id, "b1");

    // A new question is a new turn: what the last Stop listed goes with the old one.
    append(&path, serde_json::from_str(&next).unwrap());
    index.update(Agent::Claude, &path, false).unwrap();
    let card = index.card(key).unwrap().unwrap();
    assert_eq!(card.background, None);
    assert!(card.shells.is_empty());
}
