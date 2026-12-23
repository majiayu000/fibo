//! A log that cannot be read, or whose saved row cannot be, holds back no other session.
use super::*;

fn swapped_while_read(bad: &Path) -> Phase1ReadHook {
    // Whatever opens it finds another file there: the read fails however often it is tried.
    let bad = bad.to_owned();
    std::sync::Arc::new(move |path: &Path| {
        if path == bad {
            let next = bad.with_extension("next");
            fs::write(&next, line("bad")).unwrap();
            fs::rename(&next, &bad).unwrap();
        }
    })
}
fn three(f: &Fixture) -> [PathBuf; 3] {
    ["a-good", "bad", "c-good"].map(|id| {
        let path = f.0.join(format!("logs/{id}.jsonl"));
        fs::write(&path, format!("{}{}", line(id), ask(id))).unwrap();
        path
    })
}
fn ids(i: &Index) -> Vec<String> {
    let mut ids: Vec<_> = (i.cached().unwrap().into_iter().map(|t| t.cli_id)).collect();
    ids.sort();
    ids
}
fn saved_event(i: &Index) -> i64 {
    i.db.query_row("SELECT event_id FROM log_index", [], |r| r.get(0))
        .unwrap()
}
fn spoil(i: &Index, column: &str, path: &Path) {
    let changed = i.db.execute(
        &format!("UPDATE session_content SET {column}='{{\"title\":' WHERE path=?1"),
        [path.to_str().unwrap()],
    );
    assert_eq!(changed.unwrap(), 1);
}

#[test]
fn one_bad_log_in_a_batch_leaves_the_others_and_the_checkpoint_moving() {
    let f = Fixture::new();
    let paths = three(&f);
    let mut i = f.index();
    i.initialize().unwrap();
    i.reset_checkpoint(10).unwrap();
    i.on_phase1_read = Some(swapped_while_read(&paths[1]));
    let found = i.update_many(paths.clone(), 11).unwrap();
    i.flush().unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(ids(&i), ["a-good", "c-good"]);
    assert_eq!(saved_event(&i), 11);

    // It is named with its reason, asked for again only once due, and then read.
    let unread = i.unread().unwrap();
    assert_eq!(
        unread.keys().collect::<Vec<_>>(),
        [paths[1].to_str().unwrap()]
    );
    let opens = i.counts.opens;
    assert!(i.unread_due().unwrap().is_empty());
    i.update_many([paths[1].clone()], 12).unwrap();
    assert_eq!(i.counts.opens, opens, "unchanged and not due: not opened");
    assert!(i.flush_due().unwrap() <= Duration::from_secs(1));
    i.on_phase1_read = None;
    std::thread::sleep(i.flush_due().unwrap());
    let due = i.unread_due().unwrap();
    assert_eq!(due, paths[1..2]);
    assert_eq!(i.update_many(due, 12).unwrap().len(), 1);
    assert!(i.unread().unwrap().is_empty());
    i.flush().unwrap();
    assert_eq!(
        i.flush_due(),
        None,
        "nothing waits: an idle host never wakes"
    );
}

/// Written to again, it is read without waiting for its turn.
#[test]
fn a_bad_log_that_changes_is_read_at_once() {
    let f = Fixture::new();
    let paths = three(&f);
    let mut i = f.index();
    i.initialize().unwrap();
    i.on_phase1_read = Some(swapped_while_read(&paths[1]));
    i.update_many(paths.clone(), 11).unwrap();
    i.on_phase1_read = None;
    fs::write(&paths[1], format!("{}{}", line("bad"), ask("later"))).unwrap();
    assert_eq!(i.update_many([paths[1].clone()], 12).unwrap().len(), 1);
    assert!(i.unread().unwrap().is_empty());
}

#[test]
fn a_walk_passes_a_log_it_cannot_read() {
    let f = Fixture::new();
    let paths = three(&f);
    let mut i = f.index();
    i.on_phase1_read = Some(swapped_while_read(&paths[1]));
    i.initialize().unwrap();
    i.bootstrap().unwrap();
    assert_eq!(ids(&i), ["a-good", "c-good"]);
    let scopes = [f.0.join("logs")];
    let mut recovery = Recovery::new(&i, &scopes);
    while !recovery.step(&mut i).unwrap().0 {}
}

/// Read from the log's own text, a time no database column holds failed every batch.
#[test]
fn a_time_out_of_range_in_one_log_does_not_fail_the_batch() {
    let f = Fixture::new();
    let paths = three(&f);
    let far = r#"{"type":"response_item","timestamp":18446744073709551615,"payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"far"}]}}"#;
    fs::write(&paths[1], format!("{}{far}\n", line("bad"))).unwrap();
    let mut i = f.index();
    i.initialize().unwrap();
    i.update_many(paths, 11).unwrap();
    assert_eq!(ids(&i), ["a-good", "bad", "c-good"]);
}

#[test]
fn a_saved_row_that_does_not_parse_is_read_again_from_its_log() {
    for column in ["parser", "projection"] {
        let f = Fixture::new();
        let paths = three(&f);
        let mut i = f.index();
        i.initialize().unwrap();
        i.bootstrap().unwrap();
        // Long quiet: neither recent nor grown since, so nothing else reads it again.
        i.recent_days = 0;
        let key = paths[1].to_str().unwrap();
        let before = i.card(key).unwrap().unwrap();
        assert_eq!(before.asks.len(), 1);
        spoil(&i, column, &paths[1]);
        drop(i);

        let mut i = f.index();
        i.recent_days = 0;
        // A reader goes on: with the card when only the parser's half is spoilt.
        let shown = i.card(key).unwrap();
        assert_eq!(shown.is_some(), column == "parser");
        i.initialize().unwrap();
        i.bootstrap().unwrap();
        assert_eq!(i.update_many(paths.clone(), 11).unwrap().len(), 3);
        let after = i.card(key).unwrap().expect("rebuilt");
        assert_eq!(after.asks, before.asks, "{column}");
        assert_eq!(i.original_words(key).unwrap(), "bad", "{column}");
    }
}

/// The row may be all that is left of a log on a disk that is away: nothing drops it until
/// there is something to put in its place.
#[test]
fn a_damaged_row_stays_while_its_log_cannot_be_reached() {
    let f = Fixture::new();
    let paths = three(&f);
    let mut i = f.index();
    i.initialize().unwrap();
    i.bootstrap().unwrap();
    spoil(&i, "parser", &paths[1]);
    fs::rename(f.0.join("logs"), f.0.join("away")).unwrap();
    assert!(i.update_many(paths.clone(), 11).unwrap().is_empty());
    let rows = |i: &Index| -> i64 {
        i.db.query_row(
            "SELECT (SELECT count(*) FROM session_content WHERE path=?1)
                  + (SELECT count(*) FROM session_records WHERE path=?1 AND kind='user')",
            [paths[1].to_str().unwrap()],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(rows(&i), 2);
    fs::rename(f.0.join("away"), f.0.join("logs")).unwrap();
    i.update_many(paths.clone(), 12).unwrap();
    assert!(i.card(paths[1].to_str().unwrap()).unwrap().is_some());
}

/// A child's log moves its parent's card: the parent's damaged row must not undo the
/// child's write, and is itself due to be read again.
#[test]
fn a_damaged_parent_does_not_fail_its_childs_batch() {
    let f = Fixture::new();
    let (parent, child) = (f.0.join("logs/parent.jsonl"), f.0.join("logs/child.jsonl"));
    fs::write(&parent, format!("{}{}", line("parent"), ask("go"))).unwrap();
    let meta = r#"{"type":"session_meta","payload":{"id":"child","cwd":"/tmp","source":{"subagent":{"thread_spawn":{"parent_thread_id":"parent","depth":1,"agent_nickname":"kid"}}}}}"#;
    fs::write(&child, format!("{meta}\n")).unwrap();
    let mut i = f.index();
    i.initialize().unwrap();
    i.bootstrap().unwrap();
    assert!(i.is_subagent(child.to_str().unwrap()).unwrap());
    drop(i);
    let mut i = f.index();
    spoil(&i, "parser", &parent);
    fs::write(&child, format!("{meta}\n{}", ask("more"))).unwrap();
    i.update_many([child.clone()], 11).unwrap();
    assert_eq!(i.unread_due().unwrap(), std::slice::from_ref(&parent));
    i.update_many([parent.clone()], 12).unwrap();
    assert!(i.card(parent.to_str().unwrap()).unwrap().is_some());
}
