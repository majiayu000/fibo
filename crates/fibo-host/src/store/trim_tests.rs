use super::*;

fn db() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    crate::content::schema(&db).unwrap();
    db
}

/// Rows as an older build wrote them: a call and its output, `n` times, between words.
fn older_build(db: &Connection, from: i64, n: i64) {
    let mut add = db
        .prepare("INSERT INTO session_records VALUES('log',1,?1,0,10,?2,?3,?4,?5)")
        .unwrap();
    for i in (from..from + n * 4).step_by(4) {
        let id = format!("c{i}");
        add.execute(params![i, "user", "跑一下测试", "", None::<i32>])
            .unwrap();
        add.execute(params![i + 1, "tool_call", "Bash {}", id, None::<i32>])
            .unwrap();
        add.execute(params![i + 2, "tool_result", "输出".repeat(50), id, 1])
            .unwrap();
        add.execute(params![i + 3, "assistant", "没过", "", None::<i32>])
            .unwrap();
    }
}
fn count(db: &Connection, what: &str) -> i64 {
    db.query_row(
        &format!("SELECT count(*) FROM session_records WHERE {what}"),
        [],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn only_the_output_goes_and_its_row_stays() {
    let db = db();
    // More rows than one step looks at.
    let n = STEP;
    older_build(&db, 0, n);
    assert_eq!(trim(&db).unwrap(), n as usize);
    assert_eq!(count(&db, "kind='tool_result' AND text=''"), n);
    assert_eq!(count(&db, "kind='tool_result' AND exit_code=1"), n);
    assert_eq!(count(&db, "kind='tool_call' AND text='Bash {}'"), n);
    assert_eq!(count(&db, "kind='user' AND text='跑一下测试'"), n);
    assert_eq!(count(&db, "kind='assistant' AND text='没过'"), n);
}

#[test]
fn a_pass_goes_on_where_the_last_one_stopped() {
    let db = db();
    older_build(&db, 0, STEP);
    // The host went away after one step.
    prepare(&db).unwrap();
    let first = step(&db, i64::MAX).unwrap().unwrap();
    assert!(first > 0 && first < STEP as usize);
    assert_eq!(trim(&db).unwrap(), STEP as usize - first);
    assert_eq!(trim(&db).unwrap(), 0);

    // An older build ran for a while and wrote its copies again.
    older_build(&db, 1 << 20, 3);
    assert_eq!(trim(&db).unwrap(), 3);
    assert_eq!(count(&db, "kind='tool_result' AND text<>''"), 0);
}

/// Fewer rows than a step, so all come out before they go back, and gaps between them, as
/// logs read again leave. Numbered from the start again, they would end below the place
/// remembered and the rows added after them would never be looked at.
#[test]
fn rows_added_after_a_short_table_was_moved_are_still_looked_at() {
    let db = db();
    older_build(&db, 0, 10);
    db.execute("DELETE FROM session_records WHERE rowid<=20", [])
        .unwrap();
    assert_eq!(trim(&db).unwrap(), 5);
    older_build(&db, 1 << 20, 3);
    assert_eq!(trim(&db).unwrap(), 3);
    assert_eq!(count(&db, "1"), 8 * 4);
}
