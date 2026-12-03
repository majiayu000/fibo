//! A chat's generation changes when its log is rewritten, so the phone drops its cursor;
//! an index from an older build (no generation table) reads back without a backfill.
use super::*;

#[test]
fn truncation_and_inode_replacement_start_a_new_generation_and_old_indexes_need_no_backfill() {
    let f = Fixture::new();
    let path = f.0.join("logs/one.jsonl");
    fs::write(&path, line("one")).unwrap();
    let mut i = f.index();
    i.update(Agent::Codex, &path, false).unwrap();
    // An index from the previous build has records but no generation table.
    i.db.execute_batch("DROP TABLE log_generations").unwrap();
    drop(i);
    let mut i = f.index();
    assert_eq!(i.cached().unwrap()[0].cli_id, "one");
    let original = i.chat_generation(path.to_str().unwrap()).unwrap();
    assert_eq!(original, "", "old records need no backfill");
    fs::write(&path, line("x")).unwrap();
    let truncated = i.update(Agent::Codex, &path, false).unwrap().unwrap();
    assert_eq!(truncated.cli_id, "x");
    let truncated = i.chat_generation(path.to_str().unwrap()).unwrap();
    assert_ne!(original, truncated);
    let replacement = f.0.join("replacement");
    fs::write(&replacement, line("replacement")).unwrap();
    fs::rename(replacement, &path).unwrap();
    let replaced = i.update(Agent::Codex, &path, false).unwrap().unwrap();
    assert_eq!(replaced.cli_id, "replacement");
    assert_ne!(
        truncated,
        i.chat_generation(path.to_str().unwrap()).unwrap()
    );
}

#[test]
fn equal_length_rewrite_after_restart_starts_a_new_generation() {
    let f = Fixture::new();
    let path = f.0.join("logs/one.jsonl");
    let now = UNIX_EPOCH + Duration::from_secs(fibo_core::content::now());
    let write = |id, nanos| {
        fs::write(&path, line(id)).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(now + Duration::from_nanos(nanos)))
            .unwrap();
        let meta = fs::metadata(&path).unwrap();
        (
            fibo_platform::fs::file_id(&path, &meta).unwrap(),
            meta.len(),
        )
    };
    let before = write("one", 100_000_000);
    let key = path.to_str().unwrap();
    let mut index = f.index();
    index.update(Agent::Codex, &path, false).unwrap();
    let generation = index.chat_generation(key).unwrap();
    drop(index);

    let after = write("two", 200_000_000);
    assert_eq!(before, after);
    let mut index = f.index();
    assert_eq!(
        index
            .update(Agent::Codex, &path, false)
            .unwrap()
            .unwrap()
            .cli_id,
        "two"
    );
    let rewritten = index.chat_generation(key).unwrap();
    assert_ne!(generation, rewritten);
    let opens = index.counts.opens;
    index.update(Agent::Codex, &path, false).unwrap();
    assert_eq!(index.counts.opens, opens);
    assert_eq!(index.chat_generation(key).unwrap(), rewritten);
}
