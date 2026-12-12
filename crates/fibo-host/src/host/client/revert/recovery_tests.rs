use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn successful_restore_writes_a_complete_private_recovery_set_without_conflict_files() {
    let r = Repo::new();
    r.write("a", AFTER);
    r.write("b", "agent\nmanual\n");
    r.write("new", "new bytes\n");
    disk::set_permissions(r.root.join("a"), disk::Permissions::from_mode(0o640)).unwrap();
    disk::set_permissions(r.root.join("new"), disk::Permissions::from_mode(0o600)).unwrap();
    let target =
        r.codex(json!({"a": update(),"b": update(),"new":{"type":"add","content":"new bytes\n"}}));
    let preview = ticket(
        r.preview(target).unwrap(),
        &[
            ("a", Status::Restore),
            ("b", Status::Conflict),
            ("new", Status::Trash),
        ],
    );
    let undo = ticket(
        r.apply(&preview, false).unwrap(),
        &[
            ("a", Status::Restored),
            ("b", Status::Conflict),
            ("new", Status::Trashed),
        ],
    );
    let root = r.runtime.join("reverted");
    let mode = |path: &Path| disk::symlink_metadata(path).unwrap().permissions().mode() & 0o7777;
    let sets: Vec<_> = disk::read_dir(&root)
        .unwrap()
        .map(|entry| {
            let dir = entry.unwrap().path();
            let name = dir.file_name().unwrap().to_str().unwrap();
            let uuid = Uuid::parse_str(name).unwrap();
            assert_eq!(
                (uuid.to_string(), uuid.get_version_num(), uuid.get_variant()),
                (name.to_owned(), 4, uuid::Variant::RFC4122)
            );
            let images: BTreeMap<_, _> = disk::read_dir(&dir)
                .unwrap()
                .map(|entry| {
                    let e = entry.unwrap();
                    (
                        e.file_name().into_string().unwrap(),
                        (mode(&e.path()), disk::read(e.path()).unwrap()),
                    )
                })
                .collect();
            (mode(&dir), images)
        })
        .collect();
    let expected =
        json!({"root":r.root,"files":[{"path":"a","mode":416},{"path":"new","mode":384}]});
    let images = BTreeMap::from([
        ("0".to_owned(), (0o600, AFTER.as_bytes().to_vec())),
        ("1".to_owned(), (0o600, b"new bytes\n".to_vec())),
        (
            "manifest.json".to_owned(),
            (0o600, serde_json::to_vec(&expected).unwrap()),
        ),
    ]);
    assert_eq!((mode(&root), sets), (0o700, vec![(0o700, images)]));
    assert_eq!(
        r.apply(&undo, true).unwrap(),
        done(&[("a", Status::Undone), ("new", Status::Undone)])
    );
    assert_eq!(
        (mode(&r.root.join("a")), mode(&r.root.join("new"))),
        (0o640, 0o600)
    );
}

#[test]
fn backup_verification_rejects_wrong_bytes_and_wider_permissions() {
    let r = Repo::new();
    let path = r.runtime.join("manifest.json");
    let check = || {
        super::super::backup::verify(&r.runtime, "manifest.json", b"safe")
            .map_err(|e| e.to_string())
    };
    let refused = Err(t!("无法核对还原备份，文件未改动").to_owned());
    fs::write_private(&path, b"oops").unwrap();
    assert_eq!(check(), refused);
    fs::write_private(&path, b"safe").unwrap();
    assert_eq!(check(), Ok(()));
    disk::set_permissions(&path, disk::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(check(), refused);
}

#[test]
fn a_display_equivalent_newline_rewrite_invalidates_the_original_git_view() {
    let r = Repo::new();
    let index = r.index();
    let displayed = || {
        let reply = dispatch(
            &r.shared,
            Request::GitChanges {
                terminal: "term".into(),
            },
        )
        .unwrap();
        serde_json::to_value(reply).unwrap()
    };
    let expected = json!({"GitChanges":{"cwd":r.root,"branch":"fixture","files":[{
        "path":"new","status":"?","added":1,"removed":0,"patch":"@@ -0,0 +1,1 @@\n+new\n","truncated":false}],
        "added":1,"removed":0,"truncated":false,"checks":[]}});
    r.write("new", "new\r\n");
    let old = r.target("new");
    assert_eq!(displayed(), expected);
    let original = r.state("new").image.unwrap();
    for text in ["new\n", "new"] {
        r.write("new", text);
        disk::File::open(r.root.join("new"))
            .unwrap()
            .set_times(disk::FileTimes::new().set_modified(original.modified))
            .unwrap();
        let actual = r.state("new");
        let mut wanted = original.clone();
        wanted.contents.bytes = text.as_bytes().to_vec();
        assert_eq!(actual.image.as_ref(), Some(&wanted));
        assert_eq!(displayed(), expected);
        assert_eq!(
            r.preview(old.clone()).unwrap_err().to_string(),
            t!("会话、目录或文件已变化，请重新打开改动面板")
        );
        assert_eq!((r.state("new"), r.index()), (actual, index.clone()));
    }
}

#[test]
fn a_literal_crlf_file_round_trips_and_converted_worktrees_refuse_writes() {
    let r = Repo::new();
    let before = "old\r\nunchanged\r\n";
    let after = "agent\r\nunchanged\r\n";
    r.write("a", before);
    r.git(&["add", "a"]);
    r.git(&["commit", "-qm", "literal CRLF"]);
    let index = r.index();
    r.write("a", after);
    let turn = r.codex(json!({"a":update()}));
    let id = ticket(r.preview(turn).unwrap(), &[("a", Status::Restore)]);
    let undo = ticket(r.apply(&id, false).unwrap(), &[("a", Status::Restored)]);
    r.verify(&[("a", before), ("b", BEFORE), ("c", BEFORE)], "", &index);
    assert_eq!(
        r.apply(&undo, true).unwrap(),
        done(&[("a", Status::Undone)])
    );
    r.verify(
        &[("a", after), ("b", BEFORE), ("c", BEFORE)],
        " M a\0",
        &index,
    );
    r.write("b", after);
    let manual = r.state("b");
    let id = ticket(r.preview(r.target("b")).unwrap(), &[("b", Status::Restore)]);
    r.git(&["config", "core.autocrlf", "true"]);
    assert_eq!(
        r.apply(&id, false).unwrap(),
        done(&[("b", Status::Unsupported)])
    );
    for setting in ["true", "input"] {
        r.git(&["config", "core.autocrlf", setting]);
        assert_eq!(
            r.preview(r.target("b")).unwrap(),
            done(&[("b", Status::Unsupported)])
        );
    }
    r.git(&["config", "core.autocrlf", "false"]);
    for attr in ["text", "text=auto", "eol=crlf", "crlf"] {
        r.write(".gitattributes", &format!("b {attr}\n"));
        assert_eq!(
            r.preview(r.target("b")).unwrap(),
            done(&[("b", Status::Unsupported)])
        );
    }
    assert_eq!((r.state("b"), r.index()), (manual, index));
}

#[test]
fn damage_after_persistence_prevents_the_first_file_and_index_write() {
    let r = Repo::new();
    r.write("a", AFTER);
    r.write("b", AFTER);
    let index = r.index();
    let original = [r.state("a"), r.state("b"), r.state("c")];
    let target = r.codex(json!({"a":update(),"b":update()}));
    for name in ["manifest.json", "0", "1"] {
        let plan = Plan::preview(&r.shared, target.clone()).unwrap();
        let result = plan.apply_checked(
            &r.shared,
            false,
            Some(&r.trash),
            |dir| {
                let path = dir.join(name);
                if name == "1" {
                    disk::set_permissions(path, disk::Permissions::from_mode(0o644))
                } else {
                    let mut bytes = disk::read(&path)?;
                    bytes[0] ^= 1;
                    disk::write(path, &bytes)
                }
            },
            || Ok(()),
        );
        assert_eq!(
            result.unwrap_err().to_string(),
            t!("无法核对还原备份，文件未改动")
        );
        assert_eq!([r.state("a"), r.state("b"), r.state("c")], original);
        r.verify(
            &[("a", AFTER), ("b", AFTER), ("c", BEFORE)],
            " M a\0 M b\0",
            &index,
        );
    }
}

#[test]
fn a_failed_disposal_reports_the_retained_original_and_preserves_the_undo() {
    let r = Repo::new();
    r.write("a", AFTER);
    let index = r.index();
    let original = r.state("a");
    let plan = Plan::preview(&r.shared, r.target("a")).unwrap();
    let result = plan
        .apply_checked(
            &r.shared,
            false,
            Some(&r.trash),
            |_| Ok(()),
            || Err(io::ErrorKind::PermissionDenied.into()),
        )
        .unwrap();
    let survivor = disk::read_dir(&r.root)
        .unwrap()
        .map(Result::unwrap)
        .find(|entry| entry.file_name().to_string_lossy().starts_with(".fibo-"))
        .unwrap()
        .file_name()
        .into_string()
        .unwrap();
    let [_, _, time, serial]: [&str; 4] =
        survivor.split('-').collect::<Vec<_>>().try_into().unwrap();
    let name = format!(
        ".fibo-{}-{}-{}",
        std::process::id(),
        time.parse::<u128>().unwrap(),
        serial.parse::<u64>().unwrap()
    );
    assert_eq!(survivor, name);
    let undo = ticket(
        result,
        &[(
            "a",
            Status::RestoredWithWarning(t!("原件保留在 {path}", path = name)),
        )],
    );
    assert_eq!(r.state(&name), original);
    r.verify(
        &[("a", BEFORE), ("b", BEFORE), ("c", BEFORE), (&name, AFTER)],
        &format!("?? {name}\0"),
        &index,
    );
    assert_eq!(
        r.apply(&undo, true).unwrap(),
        done(&[("a", Status::Undone)])
    );
    assert_eq!(r.state(&name), original);
    r.verify(
        &[("a", AFTER), ("b", BEFORE), ("c", BEFORE), (&name, AFTER)],
        &format!(" M a\0?? {name}\0"),
        &index,
    );
}
