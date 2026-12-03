use super::*;

/// The startup sweep deletes an expired recovery marker from the store, not only from
/// memory: it runs once this host owns the runtime, so the commit that prunes the
/// workspace is the one that removes the row. The terminal's own row stays — history is
/// not deleted, only the question of whether to reopen it.
#[test]
fn a_listing_expired_at_start_is_deleted_from_the_store() {
    let mut h = Host::start();
    h.setup();
    h.call(h.launch("gone", "exit 0")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let w = h.workspace();
        if w.terminals
            .iter()
            .any(|t| t.id == "gone" && t.state == ProcessState::Exited)
        {
            break;
        }
        assert!(Instant::now() < deadline, "the shell never ended");
        std::thread::sleep(Duration::from_millis(25));
    }
    h.child.kill().unwrap();
    h.child.wait().unwrap();
    // What a restart leaves behind: a stopped terminal no tab shows, listed to reopen,
    // whose recorded interruption is older than the keeping window.
    let db = rusqlite::Connection::open(h.root.join("workbench.sqlite")).unwrap();
    db.execute_batch(
        "DELETE FROM tab_layout_nodes; DELETE FROM tab_order; DELETE FROM tabs;
         UPDATE terminals SET process_state='Exited', pid=NULL;
         INSERT INTO lost_agents VALUES('gone', NULL);
         INSERT INTO lost_shell_since VALUES('gone', unixepoch() - 31*86400);",
    )
    .unwrap();
    drop(db);
    h.child = fixture_command(&h.root)
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn_tied()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if h.call(Request::Workspace).is_ok() {
            break;
        }
        assert!(Instant::now() < deadline, "the host never came back");
        std::thread::sleep(Duration::from_millis(25));
    }
    let db = rusqlite::Connection::open(h.root.join("workbench.sqlite")).unwrap();
    let left: i64 = db
        .query_row("SELECT COUNT(*) FROM lost_agents", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0, "the expired listing is still in the store");
    let kept: i64 = db
        .query_row("SELECT COUNT(*) FROM terminals WHERE id='gone'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(kept, 1, "the terminal's own row is history and stays");
}
