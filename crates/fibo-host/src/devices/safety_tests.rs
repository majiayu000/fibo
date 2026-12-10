use super::*;

#[test]
fn a_corrupt_or_unreadable_machine_code_is_never_overwritten() {
    let dir = std::env::temp_dir().join(format!("kl-code-bad-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("workbench.sock");
    let code_file = dir.join("remote-code");

    for bad in ["not-a-valid-code", ""] {
        std::fs::write(&code_file, bad).unwrap();
        assert!(
            machine_code(&socket, false).is_err(),
            "corrupt code must error for {bad:?}"
        );
        assert!(
            machine_code(&socket, true).is_err(),
            "rotating a corrupt code must error for {bad:?}"
        );
        assert_eq!(std::fs::read_to_string(&code_file).unwrap(), bad);
    }

    #[cfg(unix)]
    {
        let _ = std::fs::remove_file(&code_file);
        std::os::unix::fs::symlink("missing-code", &code_file).unwrap();
        assert!(machine_code(&socket, false).is_err());
        assert!(machine_code(&socket, true).is_err());
        assert!(std::fs::symlink_metadata(&code_file)
            .unwrap()
            .file_type()
            .is_symlink());
        std::fs::remove_file(&code_file).unwrap();
    }

    // Absent file still generates and saves normally.
    let valid = machine_code(&socket, false).unwrap();
    assert_eq!(machine_code(&socket, false).unwrap(), valid);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn set_machine_name_replaces_atomically_without_deleting_first() {
    let dir = std::env::temp_dir().join(format!("kl-mname-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("workbench.sock");
    assert_eq!(set_machine_name(&socket, "first").unwrap().name, "first");
    assert_eq!(set_machine_name(&socket, "second").unwrap().name, "second");
    // When replacement fails (a directory sits at machine-name), it is not deleted first.
    let name_path = name_file(&socket);
    std::fs::remove_file(&name_path).unwrap();
    std::fs::create_dir(&name_path).unwrap();
    assert!(set_machine_name(&socket, "third").is_err());
    assert!(name_path.is_dir());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn last_seen_caches_unchanged_logs_and_reads_appends_and_rotations() {
    let dir = std::env::temp_dir().join(format!("kl-seen-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("workbench.sock");
    let path = log_file(&socket);

    // First log entry read once.
    log(&path, json!({ "event": "connected", "device": "d1" }));
    let r0 = last_seen::read_count();
    let seen = last_seen(&socket);
    let r1 = last_seen::read_count();
    assert!(seen.contains_key("d1"));
    assert!(r1 > r0);

    // Unchanged log hits cache with zero extra file opens.
    let seen2 = last_seen(&socket);
    assert_eq!(seen2, seen);
    assert_eq!(last_seen::read_count(), r1);

    // Appended entry is picked up incrementally.
    log(
        &path,
        json!({ "event": "op", "device": "d1", "op": "list" }),
    );
    log(&path, json!({ "event": "connected", "device": "d2" }));
    let seen3 = last_seen(&socket);
    assert!(seen3.contains_key("d1") && seen3.contains_key("d2"));

    // Rotation keeps previous file's entries and reads new file's entries.
    std::fs::rename(&path, previous(&path)).unwrap();
    log(&path, json!({ "event": "connected", "device": "d3" }));
    let seen4 = last_seen(&socket);
    assert!(seen4.contains_key("d1") && seen4.contains_key("d2") && seen4.contains_key("d3"));

    std::fs::remove_dir_all(&dir).unwrap();
}
