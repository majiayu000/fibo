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
