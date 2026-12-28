//! A log whose modification time moved without a byte changing (Claude Code touches an
//! idle conversation's log about once an hour) is not a rewrite and not activity.
use super::*;
use std::io::Write;

/// 2026-11-03T13:13:53Z, the newest record of `log`.
const NEWEST: u64 = 1_793_711_633;

fn log() -> String {
    let at =
        |t: &str, payload: &str| format!("{{\"timestamp\":\"2026-11-03T13:{t}Z\",{payload}}}\n");
    let user = "\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"看看\"}]}";
    [
        at("12:54.164", "\"type\":\"session_meta\",\"payload\":{\"id\":\"idle\",\"cwd\":\"/repo\",\"originator\":\"codex-tui\",\"source\":\"cli\"}"),
        at("12:54.164", "\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"}"),
        at("12:59.704", user),
        at("13:53.882", "\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\"}"),
    ]
    .concat()
}

fn set_modified(path: &Path, secs: u64) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(secs)))
        .unwrap();
}

fn updated(index: &mut Index, path: &Path) -> u64 {
    index
        .update(Agent::Codex, path, false)
        .unwrap()
        .unwrap()
        .updated
}

#[test]
fn a_log_whose_time_alone_moved_keeps_its_place_its_chat_and_its_time() {
    let f = Fixture::new();
    let path = f.0.join("logs/idle.jsonl");
    fs::write(&path, log()).unwrap();
    set_modified(&path, NEWEST + 1);
    let mut index = f.index();
    assert_eq!(updated(&mut index, &path), NEWEST + 1);
    let key = path.to_str().unwrap();
    let generation = index.chat_generation(key).unwrap();

    // An hour later the time moves; not a byte does. The log is checked, not parsed again,
    // and the conversation is as old as its newest record.
    set_modified(&path, NEWEST + 3600);
    let (bytes, writes) = (index.counts.bytes, index.counts.writes);
    assert_eq!(updated(&mut index, &path), NEWEST);
    assert_eq!(index.counts.bytes - bytes, log().len() as u64);
    assert_eq!(index.counts.writes - writes, 1, "only the cursor");
    assert_eq!(index.chat_generation(key).unwrap(), generation);

    // After a restart the touch is already known: nothing is read.
    drop(index);
    let mut index = f.index();
    assert_eq!(updated(&mut index, &path), NEWEST);
    assert_eq!(index.counts.bytes, 0);
    assert_eq!(index.chat_generation(key).unwrap(), generation);
}

#[test]
fn a_touch_an_older_index_took_for_activity_dates_the_log_by_its_newest_record() {
    let f = Fixture::new();
    let path = f.0.join("logs/idle.jsonl");
    fs::write(&path, log()).unwrap();
    set_modified(&path, NEWEST + 1);
    let mut index = f.index();
    updated(&mut index, &path);
    let key = path.to_str().unwrap();

    // Indexed by a build before digests, which kept a touch as the log's time.
    let touched = NEWEST + 7200;
    index.db.execute("DELETE FROM log_digest", []).unwrap();
    index
        .db
        .execute("UPDATE log_files SET updated=?1", [touched as i64])
        .unwrap();
    drop(index);
    let mut index = f.index();
    set_modified(&path, touched + 3600);
    assert_eq!(
        updated(&mut index, &path),
        NEWEST,
        "read again once, dated by its records"
    );
    let generation = index.chat_generation(key).unwrap();

    // From then on a touch is only a touch.
    set_modified(&path, touched + 7200);
    let writes = index.counts.writes;
    assert_eq!(updated(&mut index, &path), NEWEST);
    assert_eq!(index.counts.writes - writes, 1);
    assert_eq!(index.chat_generation(key).unwrap(), generation);
}

#[test]
fn an_appended_line_after_a_touch_moves_the_time_to_the_append() {
    let f = Fixture::new();
    let path = f.0.join("logs/idle.jsonl");
    fs::write(&path, log()).unwrap();
    set_modified(&path, NEWEST + 1);
    let mut index = f.index();
    updated(&mut index, &path);
    set_modified(&path, NEWEST + 3600);
    assert_eq!(updated(&mut index, &path), NEWEST);
    let more = "{\"timestamp\":\"2026-11-03T15:00:00Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"}}\n";
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(more.as_bytes())
        .unwrap();
    set_modified(&path, NEWEST + 6000);
    assert_eq!(updated(&mut index, &path), NEWEST + 6000);

    // The digest carried across the append still knows the next touch.
    set_modified(&path, NEWEST + 9600);
    let writes = index.counts.writes;
    assert_eq!(updated(&mut index, &path), NEWEST + 6000);
    assert_eq!(index.counts.writes - writes, 1);
}

#[test]
fn touching_a_long_claude_log_does_not_restart_a_prompt_the_cli_settled() {
    use crate::content::Official;
    use fibo_core::content::{now, Turn};

    let f = Fixture::new();
    let root = f.0.join("logs");
    let path = root.join("idle.jsonl");
    let key = path.to_str().unwrap();
    let open = || Index::open(&f.0, vec![(Agent::Claude, root.clone())]).unwrap();
    let ask = |id: &str| {
        serde_json::json!({"type":"user","sessionId":"idle","cwd":"/repo","uuid":id,
            "timestamp":100,"message":{"content":"check again"}})
    };
    let blob = serde_json::json!({"type":"api-request-blob","data":"x".repeat(150 * 1024)});
    let meta = r#"{"type":"api-request"}"#;
    let log = format!("{}\n{blob}\n{}\n{meta:160}\n", ask("first"), ask("last"));
    fs::write(&path, &log).unwrap();
    let mut index = open();
    index.initialize().unwrap();
    index.update_many([path.clone()], 1).unwrap();
    let seen = index.card(key).unwrap().unwrap();
    assert!(seen.partial_history);
    assert_eq!(seen.turn, Turn::Running);
    index
        .official(Agent::Claude, "idle", key, Some(&Official::Idle))
        .unwrap();
    let idle = index.card(key).unwrap().unwrap();
    assert_eq!(idle.turn, Turn::Interrupted);
    drop(index);

    // The file watcher reads only the head and tail again, even after a host restart.
    let mut index = open();
    let start = now();
    for event in [2, 3] {
        set_modified(&path, start + event * 3600);
        index.update_many([path.clone()], event).unwrap();
        let after = index.card(key).unwrap().unwrap();
        assert_eq!(after.turn, idle.turn);
        assert_eq!(after.signal_at, idle.signal_at);
        assert_eq!(after.signal, idle.signal);
    }

    // Same text, location, length and second, but a different prompt.
    fs::write(&path, log.replace("\"last\"", "\"next\"")).unwrap();
    set_modified(&path, start + 4 * 3600);
    index.update_many([path.clone()], 4).unwrap();
    let new = index.card(key).unwrap().unwrap();
    assert_eq!(new.turn_key, "next");
    assert_eq!(new.turn, Turn::Running);

    // A reply in the very same second must also win, even on a same-size rewrite.
    index
        .official(Agent::Claude, "idle", key, Some(&Official::Idle))
        .unwrap();
    let reply = r#"{"type":"assistant","timestamp":100,"message":{"content":"working"}}"#;
    let changed = log
        .replace("\"last\"", "\"next\"")
        .replace(&format!("{meta:160}"), &format!("{reply:160}"));
    assert_eq!(changed.len(), log.len());
    fs::write(&path, changed).unwrap();
    set_modified(&path, start + 5 * 3600);
    index.update_many([path.clone()], 5).unwrap();
    let working = index.card(key).unwrap().unwrap();
    assert_eq!(working.last_reply, "working");
    assert_eq!(working.turn, Turn::Running);
}
