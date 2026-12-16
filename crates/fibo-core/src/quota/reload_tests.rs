use super::*;

/// One file, two sources, different pointers: each reads its own number, and a pointer
/// changed in the declaration takes effect though the file did not change.
#[test]
fn sources_sharing_a_file_each_read_their_own_pointer() {
    let root = std::env::temp_dir().join(format!("kl-quota-shared-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("plugins/q");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        r#"{"api":1,"id":"q","name":"q","provides":["quota"]}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("quota.json"),
        r#"{"api":1,"sources":[
          {"agent":"claude","file":"s.json","windows":[{"minutes":300,"used":"/claude"}]},
          {"agent":"codex","file":"s.json","windows":[{"minutes":300,"used":"/codex"}]}]}"#,
    )
    .unwrap();
    std::fs::create_dir_all(root.join("plugin-data/q")).unwrap();
    std::fs::write(
        root.join("plugin-data/q/s.json"),
        r#"{"claude":11,"codex":77}"#,
    )
    .unwrap();
    crate::plugin::install(&root);
    install();
    let used = || -> Vec<(String, u16)> {
        from_plugins()
            .into_iter()
            .map(|(a, q)| (a.key().to_owned(), q.windows[0].used))
            .collect()
    };
    assert_eq!(
        used(),
        [("Claude".to_owned(), 11), ("Codex".to_owned(), 77)]
    );
    std::fs::write(
        dir.join("quota.json"),
        r#"{"api":1,"sources":[{"agent":"claude","file":"s.json","windows":[{"minutes":300,"used":"/codex"}]}]}"#,
    )
    .unwrap();
    // Loading the files and parsing them can take long enough for a concurrent
    // quota request to start all the command loops. It must still see the old
    // definitions under their own revision.
    let original = source_revision();
    let mut during = None;
    reload_from(|| {
        assert_eq!(
            used(),
            [("Claude".to_owned(), 11), ("Codex".to_owned(), 77)]
        );
        during = Some(source_revision());
        load(vec![])
    });
    assert!(used().is_empty());
    assert_eq!(
        during,
        Some(original),
        "the old sources took the new revision"
    );
    assert_ne!(source_revision(), original);

    // Only the real plugin reload can restore the source with its new pointer.
    crate::plugin::reload();
    assert_eq!(used(), [("Claude".to_owned(), 77)]);

    // A command that finishes after a new command has claimed its old index
    // cannot replace or clear the new reading.
    let sample = |at| {
        Some(Quota {
            at,
            ..Default::default()
        })
    };
    record_command(source_revision(), 0, sample(2));
    record_command(original, 0, sample(1));
    record_command(original, 0, None);
    assert_eq!(RAN.lock().unwrap().as_ref().unwrap()[&0].at, 2);

    let _ = std::fs::remove_dir_all(&root);
}
