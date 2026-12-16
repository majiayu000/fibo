use super::*;

fn runtime() -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("fibo-schema-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn version(db: &Connection) -> i32 {
    db.pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap()
}

#[test]
fn schema_stamp_follows_the_startup_commit_and_keeps_existing_data() {
    let root = runtime();
    let (mut store, blank) = Store::open(&root).unwrap();
    assert_eq!(version(&store.0), SCHEMA_VERSION);
    let mut workspace = blank.clone();
    workspace
        .edit(Edit::AddSpace(Space {
            id: "existing".into(),
            name: "Existing".into(),
            cwd: "/tmp".into(),
        }))
        .unwrap();
    store.save(&blank, &workspace).unwrap();
    // The same layout before Fibo first recorded an explicit version.
    store.0.pragma_update(None, "user_version", 0).unwrap();
    drop(store);

    let candidate = Store::begin_startup(&root).unwrap();
    let observer = Connection::open(root.join("workbench.sqlite")).unwrap();
    assert_eq!(version(&candidate.0), SCHEMA_VERSION);
    assert_eq!(version(&observer), 0);
    drop(candidate);
    assert_eq!(version(&observer), 0);

    let (store, workspace) = Store::open(&root).unwrap();
    assert_eq!(version(&observer), SCHEMA_VERSION);
    assert_eq!(workspace.spaces[0].id, "existing");
    drop((store, observer));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn an_old_receipt_is_not_a_permit_for_a_new_operation() {
    use fibo_core::protocol::RequestId;
    let root = runtime();
    let (store, _) = Store::open(&root).unwrap();
    let id = RequestId::fresh();
    store.0.execute_batch("DROP TABLE request_intents").unwrap();
    // Same four-column insert as the previous host, including a pending shutdown.
    store
        .0
        .execute(
            "INSERT INTO requests VALUES(?1,?2,unixepoch(),?3)",
            params![id.client, id.id, "\0started"],
        )
        .unwrap();
    let old = r#"{"host_instance":"previous","targets":[{"terminal":"original","pid":0,"started":null}]}"#;
    store
        .0
        .execute(
            "INSERT INTO close_requests VALUES(?1,?2,?3)",
            params![id.client, id.id, old],
        )
        .unwrap();
    drop(store);
    let (preflight, _) = Store::open_existing_for_handoff(&root, &Default::default()).unwrap();
    let exists = |store: &Store| store.0.table_exists(None, "request_intents").unwrap();
    assert!(!exists(&preflight));
    drop(preflight);
    drop(Store::begin_startup(&root).unwrap());
    let (preflight, _) = Store::open_existing_for_handoff(&root, &Default::default()).unwrap();
    assert!(
        !exists(&preflight),
        "an aborted handoff rolls back the schema"
    );
    drop(preflight);
    let (store, _) = Store::open(&root).unwrap();
    assert!(exists(&store));
    let other = NamedWrite::new(&id, "different operation").unwrap();
    assert!(store
        .replay(other)
        .unwrap_err()
        .to_string()
        .contains("旧回执"));
    assert_eq!(
        store.pending_close(&id).unwrap().unwrap().targets[0].terminal,
        "original"
    );
    assert_eq!(
        store.settled(&id).unwrap(),
        Some(Err(REQUEST_UNSURE.into()))
    );
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_future_schema_is_refused_without_rewriting_the_database() {
    let root = runtime();
    let file = root.join("workbench.sqlite");
    let db = Connection::open(&file).unwrap();
    db.execute_batch(
        "CREATE TABLE future_fixture(value TEXT); INSERT INTO future_fixture VALUES('keep');",
    )
    .unwrap();
    db.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    drop(db);
    let original = std::fs::read(&file).unwrap();
    let error = Store::begin_startup(&root)
        .err()
        .expect("future schema must be refused");
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    let error = Store::open_existing_for_handoff(&root, &Default::default())
        .err()
        .expect("handoff preflight must refuse a future schema");
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert_eq!(std::fs::read(&file).unwrap(), original);
    assert!(!root.join("workbench.sqlite-wal").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn handoff_preflight_does_not_create_a_database() {
    let root = runtime();
    assert!(Store::open_existing_for_handoff(&root, &Default::default()).is_err());
    assert!(!root.join("workbench.sqlite").exists());
    std::fs::remove_dir_all(root).unwrap();
}
