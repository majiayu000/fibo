use super::*;
use crate::store::SCHEMA_VERSION;
use fibo_core::model::*;
use fibo_core::protocol::RequestId;

/// Every table that is copied. A new one is copied too unless `LEFT_OUT` names it: say here
/// that it should be, or there that it is rebuilt or must not come back.
const COPIED: [&str; 36] = [
    "addspace_requests",
    "agent_bindings",
    "agent_launch",
    "agent_sessions",
    "app_keep_awake",
    "app_settings",
    "app_sound",
    "client_state",
    "lost_agents",
    "lost_shell_since",
    "meta",
    "notification_receipts",
    "open_requests",
    "outcome_history",
    "outcome_requests",
    "outcome_turns",
    "pinned_terminals",
    "quiet_spaces",
    "removed_spaces",
    "request_intents",
    "requests",
    "review_branches",
    "seen_turns",
    "session_names",
    "settled_pins_dropped",
    "space_last_cwd",
    "spaces",
    "tab_layout_nodes",
    "tab_order",
    "tabs",
    "task_criteria",
    "task_logs",
    "task_outcomes",
    "task_steps",
    "tasks",
    "terminals",
];

struct Root(PathBuf);
impl Root {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("fibo-backup-{}", uuid::Uuid::new_v4()));
        fibo_platform::fs::create_private_dir(&root).unwrap();
        Self(root.canonicalize().unwrap())
    }
    fn main(&self) -> PathBuf {
        self.0.join("workbench.sqlite")
    }
    fn add_space(&self, id: &str) {
        let (mut store, before) = Store::open(&self.0).unwrap();
        let mut after = before.clone();
        after
            .edit(Edit::AddSpace(Space {
                id: id.into(),
                name: id.into(),
                cwd: "/tmp".into(),
            }))
            .unwrap();
        store.save(&before, &after).unwrap();
    }
    fn spaces(&self) -> Vec<String> {
        let (_, w) = Store::open(&self.0).unwrap();
        w.spaces.into_iter().map(|s| s.id).collect()
    }
    fn sql(&self, sql: &str) {
        (Connection::open(self.main()).unwrap())
            .execute_batch(sql)
            .unwrap();
    }
    fn receipt(&self, id: &RequestId, error: Option<&str>) {
        let db = Connection::open(self.main()).unwrap();
        db.execute(
            "INSERT INTO requests VALUES(?1,?2,unixepoch(),?3)",
            params![id.client, id.id, error],
        )
        .unwrap();
        db.execute(
            "INSERT INTO request_intents VALUES(?1,?2,?3)",
            params![id.client, id.id, b"intent".to_vec()],
        )
        .unwrap();
    }
    fn revision(&self) -> i64 {
        (Connection::open(self.main()).unwrap())
            .query_row("SELECT revision FROM meta", [], |r| r.get(0))
            .unwrap()
    }
    fn export(&self, kind: Kind) -> String {
        export(&self.0, kind).unwrap().unwrap().name()
    }
    /// Names in the backups folder, sorted.
    fn files(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.0.join(DIR))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn every_table_is_either_copied_or_left_out_on_purpose() {
    let root = Root::new();
    let (store, _) = Store::open(&root.0).unwrap();
    super::super::trim::prepare(&store.0).unwrap();
    let mut q = (store.0)
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite%'")
        .unwrap();
    let names: Vec<String> = (q.query_map([], |r| r.get(0)).unwrap())
        .map(Result::unwrap)
        .collect();
    for name in &names {
        let (copied, left) = (
            COPIED.contains(&name.as_str()),
            LEFT_OUT.contains(&name.as_str()),
        );
        assert!(copied != left, "{name}: copied {copied}, left out {left}");
    }
    for name in COPIED.iter().chain(&LEFT_OUT) {
        assert!(names.iter().any(|n| n == name), "no table {name}");
    }
}

#[test]
fn a_copy_opens_in_place_of_a_file_that_is_no_database_and_the_file_is_kept() {
    let root = Root::new();
    root.add_space("mine");
    root.sql(
        "INSERT INTO tasks VALUES('todo','mine','Write it','','Codex');
         INSERT INTO task_outcomes VALUES('todo','\"Open\"');
         INSERT INTO terminals VALUES('t','mine','[]','/tmp',4242,'Running',NULL,NULL);
         INSERT INTO agent_sessions VALUES('s','Codex','cli','t',1,NULL,'Open',NULL,NULL,1,'/tmp','');
         INSERT INTO session_names VALUES('s','My name');
         INSERT INTO session_content VALUES('/log','','',0,'{}','{}');",
    );
    let name = root.export(Kind::Daily);
    assert_eq!(root.files(), [name.as_str()]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = root.0.join(DIR).join(&name);
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&file), mode(&root.0.join(DIR))), (0o600, 0o700));
    }
    fs::write(root.main(), "not a database, but the only one there is").unwrap();
    assert!(Store::open(&root.0).is_err());

    let done = restore(&root.0, &name).unwrap();
    assert!(done.receipts_lost);
    let kept = done.kept.unwrap();
    assert_eq!(
        fs::read(&kept).unwrap(),
        b"not a database, but the only one there is"
    );
    assert_eq!(root.files(), [name], "the copy stays, nothing half made");
    let (store, w) = Store::open(&root.0).unwrap();
    assert_eq!(w.spaces[0].id, "mine");
    assert_eq!(w.tasks[0].title, "Write it");
    assert_eq!(w.agent_sessions[0].name, "My name");
    // Its host is gone and so is the terminal: offered to be resumed, not shown as running.
    assert_eq!(w.terminals[0].state, ProcessState::Interrupted);
    assert_eq!(w.lost_agents.get("t"), Some(&Some("s".into())));
    let logs: i64 = (store.0)
        .query_row("SELECT count(*) FROM session_content", [], |r| r.get(0))
        .unwrap();
    assert_eq!(logs, 0);
}

#[test]
fn a_request_made_after_the_copy_is_neither_done_again_nor_said_to_be_done() {
    let root = Root::new();
    root.add_space("mine");
    let [before, after, refused] = [(); 3].map(|()| RequestId::fresh());
    root.receipt(&before, None);
    let name = root.export(Kind::Daily);
    root.receipt(&after, None);
    root.receipt(&refused, Some("no"));
    root.sql("UPDATE meta SET revision=5000");
    assert!(!restore(&root.0, &name).unwrap().receipts_lost);
    assert!(root.revision() > 5000, "{}", root.revision());
    let (store, _) = Store::open(&root.0).unwrap();
    assert_eq!(store.settled(&before).unwrap(), Some(Ok(())));
    for id in [&after, &refused] {
        assert_eq!(
            store.settled(id).unwrap(),
            Some(Err(crate::store::REQUEST_UNSURE.into()))
        );
    }
    let intents: i64 = (store.0)
        .query_row("SELECT count(*) FROM request_intents", [], |r| r.get(0))
        .unwrap();
    assert_eq!(intents, 3);
}

/// A copy is of a moment ago or a week: what it says to send or start may be done already.
#[test]
fn what_the_host_would_do_by_itself_does_not_come_back() {
    let root = Root::new();
    root.add_space("mine");
    let id = RequestId::fresh();
    root.receipt(&id, Some(super::super::requests::STARTED));
    let db = Connection::open(root.main()).unwrap();
    db.execute(
        "INSERT INTO close_requests VALUES(?1,?2,?3)",
        params![
            id.client,
            id.id,
            r#"{"host_instance":"h","targets":[{"terminal":"t","pid":4242,"started":null}]}"#
        ],
    )
    .unwrap();
    drop(db);
    root.sql("INSERT INTO scheduled VALUES('due','{}')");
    let name = root.export(Kind::Daily);
    restore(&root.0, &name).unwrap();
    let (store, _) = Store::open(&root.0).unwrap();
    for table in ["close_requests", "scheduled"] {
        let rows: i64 = (store.0)
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0, "{table}");
    }
    assert_eq!(
        store.settled(&id).unwrap(),
        Some(Err(crate::store::REQUEST_UNSURE.into()))
    );
}

#[test]
fn commits_still_in_the_old_write_ahead_log_stay_with_the_old_database() {
    let root = Root::new();
    root.add_space("copied");
    let name = root.export(Kind::Daily);
    let (crashed, saved) = (root.0.join("crashed"), beside(&root.main(), "-wal"));
    fs::create_dir(&crashed).unwrap();
    // What a killed host leaves: the last commit only in the side file.
    let open = Connection::open(root.main()).unwrap();
    open.execute_batch("INSERT INTO spaces VALUES('later','later','/tmp');")
        .unwrap();
    fs::copy(root.main(), crashed.join("db")).unwrap();
    fs::copy(&saved, crashed.join("wal")).unwrap();
    drop(open);
    fs::copy(crashed.join("db"), root.main()).unwrap();
    fs::copy(crashed.join("wal"), &saved).unwrap();

    let kept = restore(&root.0, &name).unwrap().kept.unwrap();
    assert!(!saved.exists() || fs::metadata(&saved).unwrap().len() == 0);
    assert_eq!(root.spaces(), ["copied"]);
    let old = Connection::open(kept).unwrap();
    let later: bool = old
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM spaces WHERE id='later')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(later);
}

#[test]
fn nothing_is_replaced_while_a_host_runs() {
    let root = Root::new();
    root.add_space("mine");
    let name = root.export(Kind::Daily);
    root.add_space("later");
    let held = fibo_platform::fs::lock_file(&root.0.join("host.lock")).unwrap();
    held.try_lock().unwrap();
    assert!(restore(&root.0, &name).is_err());
    drop(held);
    assert_eq!(root.spaces(), ["mine", "later"]);
    assert_eq!(root.files(), [name]);
}

#[test]
fn a_copy_that_fails_leaves_the_earlier_ones_and_no_piece_of_itself() {
    let root = Root::new();
    root.add_space("mine");
    let name = root.export(Kind::Daily);
    let full = export_with(&root.0, Kind::Daily, |db| {
        // As on a full disk: SQLITE_FULL once the file wants to grow.
        db.execute_batch("PRAGMA max_page_count=8;")
            .map_err(db_error)
    });
    assert!(
        full.as_ref().is_err_and(|e| e.to_string().contains("full")),
        "{full:?}"
    );
    assert_eq!(root.files(), [name.as_str()]);
    // Pages that read but rows that do not load: not worth a place among the good ones.
    root.sql("INSERT INTO terminals VALUES('t','mine','no list','/tmp',1,'Running',NULL,NULL);");
    assert!(Store::open(&root.0).is_err());
    assert!(export(&root.0, Kind::Daily).is_err());
    before_build(&root.0, "next");
    assert_eq!(root.files(), [name.as_str()]);
}

#[test]
fn a_copy_of_a_newer_layout_is_refused_and_one_of_an_older_layout_is_brought_up() {
    let root = Root::new();
    root.add_space("mine");
    // Before the version was written down, and before one of the tables.
    root.sql("DROP TABLE seen_turns; PRAGMA user_version=0;");
    let older = root.export(Kind::Daily);
    let copy = root.0.join(DIR).join(&older);
    let newer = Backup {
        at: jiff::Timestamp::from_second(1_766_494_801).unwrap(),
        kind: Kind::Build,
    }
    .name();
    fs::copy(&copy, root.0.join(DIR).join(&newer)).unwrap();
    (Connection::open(root.0.join(DIR).join(&newer)).unwrap())
        .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    root.add_space("later");
    assert!(restore(&root.0, &newer).is_err());
    assert_eq!(root.spaces(), ["mine", "later"]);
    restore(&root.0, &older).unwrap();
    assert_eq!(root.spaces(), ["mine"]);
    let version: i32 = (Connection::open(root.main()).unwrap())
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);
}

#[test]
fn a_day_has_one_copy_a_build_has_one_and_neither_pushes_the_other_out() {
    let root = Root::new();
    assert!(daily(&root.0, jiff::Timestamp::now()).unwrap().is_none());
    root.add_space("mine");
    let now = jiff::Timestamp::now();
    assert!(daily(&root.0, now).unwrap().is_some());
    assert!(daily(&root.0, jiff::Timestamp::now()).unwrap().is_none());
    let later = jiff::Timestamp::from_second(now.as_second() + DAY + 1).unwrap();
    assert!(daily(&root.0, later).unwrap().is_some());
    let good = root.0.join(DIR).join(&root.files()[0]);
    for day in 1..=9 {
        let at = jiff::Timestamp::from_second(now.as_second() - day * DAY).unwrap();
        let old = Backup {
            at,
            kind: Kind::Daily,
        };
        fs::copy(&good, root.0.join(DIR).join(old.name())).unwrap();
    }
    before_build(&root.0, "one");
    before_build(&root.0, "one");
    let of = |kind| {
        let all = list(&root.0).unwrap();
        all.into_iter().filter(|b| b.kind == kind).count()
    };
    assert_eq!(of(Kind::Build), 1);
    root.export(Kind::Daily);
    assert_eq!((of(Kind::Daily), of(Kind::Build)), (7, 1));
}

#[test]
fn a_swap_that_fails_puts_the_old_database_back() {
    let root = Root::new();
    root.add_space("mine");
    fs::write(beside(&root.main(), "-shm"), "").unwrap();
    let missing = root.0.join("missing");
    assert!(swap(&root.main(), &missing).is_err());
    assert!(beside(&root.main(), "-shm").exists());
    let kept = fs::read_dir(&root.0).unwrap().filter(|e| {
        let name = e.as_ref().unwrap().file_name();
        name.to_string_lossy().contains("broken")
    });
    assert_eq!(kept.count(), 0);
    assert_eq!(root.spaces(), ["mine"]);
}
