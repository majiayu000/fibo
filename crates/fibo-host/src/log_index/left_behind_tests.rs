//! Rows an older index kept of the logs it saw removed (#607), and the start that forgets them.
use super::deletion::{conversation, indexed_rows, TABLES};
use super::*;

/// What an older index did when a log was removed: it dropped the cursor, nothing else.
fn drop_cursor(index: &Index, log: &Path) {
    index
        .db
        .execute(
            "DELETE FROM log_files WHERE path=?1",
            [log.to_str().unwrap()],
        )
        .unwrap();
}

/// The issue's own check: message text no indexed log owns.
fn unowned_records(index: &Index) -> i64 {
    index
        .db
        .query_row(
            "SELECT count(*) FROM session_records WHERE path NOT IN (SELECT path FROM log_files)",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_start_forgets_what_an_older_index_kept_of_a_removed_log() {
    let fixture = Fixture::new();
    let mut index = fixture.index();
    index.initialize().unwrap();
    let gone = fixture.0.join("logs/gone.jsonl");
    let kept = fixture.0.join("logs/kept.jsonl");
    conversation(&gone, "gone", "removed test prompt");
    conversation(&kept, "kept", "kept test prompt");
    index.update_many([gone.clone(), kept.clone()], 1).unwrap();
    for log in [&gone, &kept] {
        let key = log.to_str().unwrap();
        index
            .db
            .execute("INSERT INTO log_backfill VALUES (?1,1,2,3)", [key])
            .unwrap();
        index
            .db
            .execute(
                "INSERT INTO subagent_links VALUES (?1,'missing-parent','worker','Running','',0)",
                [key],
            )
            .unwrap();
        for table in TABLES {
            assert!(indexed_rows(&index, table, log) > 0, "{table}");
        }
    }
    fs::remove_file(&gone).unwrap();
    drop_cursor(&index, &gone);
    drop(index);

    let mut index = fixture.index();
    index.initialize().unwrap();
    assert!(unowned_records(&index) > 0);
    index.bootstrap().unwrap();
    for table in TABLES {
        assert_eq!(indexed_rows(&index, table, &gone), 0, "{table}");
        assert!(indexed_rows(&index, table, &kept) > 0, "{table}");
    }
    assert_eq!(unowned_records(&index), 0);
    // The workspace hears of it as of a removal seen live, and lets go of the path.
    let mut published = vec![];
    index
        .publish_removals(|paths| {
            published = paths.to_vec();
            Ok(())
        })
        .unwrap();
    assert_eq!(published, [gone.to_str().unwrap()]);
}

#[test]
fn rows_stay_while_their_log_root_is_away_or_their_file_is_there() {
    let fixture = Fixture::new();
    let mut index = fixture.index();
    index.initialize().unwrap();
    let root = fixture.0.join("logs");
    let gone = root.join("gone.jsonl");
    let still = root.join("still.jsonl");
    conversation(&gone, "gone", "removed test prompt");
    conversation(&still, "still", "still on disk");
    index.update_many([gone.clone(), still.clone()], 1).unwrap();
    fs::remove_file(&gone).unwrap();
    // An older index also dropped the cursor of a log it could not see for a while.
    drop_cursor(&index, &gone);
    drop_cursor(&index, &still);
    drop(index);

    // The log root is away, a volume not mounted yet, say: nothing says what was removed.
    let away = fixture.0.join("away");
    fs::rename(&root, &away).unwrap();
    let mut index = fixture.index();
    index.bootstrap().unwrap();
    for log in [&gone, &still] {
        assert!(indexed_rows(&index, "session_records", log) > 0);
    }
    fs::rename(&away, &root).unwrap();
    index.bootstrap().unwrap();
    assert_eq!(indexed_rows(&index, "session_records", &gone), 0);
    // A file that is there was not removed, whatever the index lost of it.
    assert!(indexed_rows(&index, "session_records", &still) > 0);
}

#[test]
#[cfg(unix)]
fn a_log_that_cannot_be_checked_keeps_its_rows() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let mut index = fixture.index();
    let dir = fixture.0.join("logs").join("private");
    let log = dir.join("a.jsonl");
    fs::create_dir(&dir).unwrap();
    conversation(&log, "a", "still cached");
    index.update(Agent::Codex, &log, true).unwrap();
    drop_cursor(&index, &log);
    let original = fs::metadata(&dir).unwrap().permissions();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
    let started = index.bootstrap();
    fs::set_permissions(&dir, original).unwrap();
    started.unwrap();
    assert!(indexed_rows(&index, "session_records", &log) > 0);
}
