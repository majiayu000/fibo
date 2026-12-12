use super::Build;

#[test]
fn a_host_is_stale_only_when_the_code_differs() {
    let dir = std::env::temp_dir().join(format!("kl-build-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let binary = dir.join("fibo");
    std::fs::write(&binary, "v1").unwrap();
    let started = Build {
        binary: binary.to_string_lossy().into_owned(),
        digest: Build::digest(&binary).unwrap(),
        pid: 1,
        handoff: true,
        guarded_chat: true,
        launch: vec![],
    };
    assert!(!started.stale(&dir.join("absent")));
    // A copy with other timestamps (re-signed, touched) is the same build.
    let copy = dir.join("bundled");
    std::fs::write(&copy, "v1").unwrap();
    assert!(!started.stale(&copy));
    std::fs::write(&copy, "v2").unwrap();
    assert!(started.stale(&copy));
    assert!(Build::default().stale(&binary), "hosts before digests");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn recognition_from_an_older_host_does_not_report_a_panic() {
    use super::RecognitionStatus;
    let mut old = serde_json::to_value(RecognitionStatus::default()).unwrap();
    let removed = old
        .as_object_mut()
        .unwrap()
        .remove("host_state_interrupted");
    assert!(removed.is_some());
    let status: RecognitionStatus = serde_json::from_value(old).unwrap();
    assert!(!status.host_state_interrupted);
}

#[test]
fn native_approval_and_git_replies_preserve_older_hosts_fields() {
    use super::Reply;
    use serde_json::json;

    let older = json!({"Approval":{"question":"Proceed?", "kind":"Edit", "subject":"a.rs"}});
    let approval: Reply = serde_json::from_value(older.clone()).unwrap();
    assert_eq!(serde_json::to_value(approval).unwrap(), older);

    let mut before_checks = json!({"GitChanges":{
        "cwd":"repo", "branch":"main", "added":2, "removed":1, "truncated":false,
        "files":[{"path":"a.rs", "status":"M", "added":2, "removed":1,
                  "patch":"-a\n+b\n+c\n", "truncated":false}]
    }});
    let changes: Reply = serde_json::from_value(before_checks.clone()).unwrap();
    before_checks["GitChanges"]["checks"] = json!([]);
    assert_eq!(serde_json::to_value(changes).unwrap(), before_checks);

    let summary = json!({"GitChanges":{
        "cwd":"repo", "branch":"", "files":[], "added":0, "removed":0,
        "truncated":false, "summary":true,
        "checks":[{"command":"test", "ok":true, "counts":"2 passed", "at":8, "stale":true}]
    }});
    let changes: Reply = serde_json::from_value(summary.clone()).unwrap();
    assert_eq!(serde_json::to_value(changes).unwrap(), summary);
}
