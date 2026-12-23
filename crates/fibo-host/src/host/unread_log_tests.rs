//! The running subscription with one log it cannot read.
use super::*;
use std::sync::atomic::AtomicBool;

fn line(id: &str) -> String {
    format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"/tmp\"}}}}\n")
}

/// The others go on, the window is told which log and why, and once it can be read it is,
/// with no file event to say so.
#[test]
fn a_bad_log_is_named_while_the_others_go_on_and_is_read_again_by_itself() {
    let root = std::env::temp_dir().join(format!("kl-unread-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(root.join("logs")).unwrap();
    let root = root.canonicalize().unwrap();
    let logs = root.join("logs");
    let bad = logs.join("bad.jsonl");
    fs::write(&bad, line("bad")).unwrap();
    fs::write(logs.join("good.jsonl"), line("good")).unwrap();
    let mut index = crate::log_index::Index::open(&root, vec![(Agent::Codex, logs)]).unwrap();
    let failing = Arc::new(AtomicBool::new(true));
    index.on_phase1_read = Some({
        let (bad, failing) = (bad.clone(), failing.clone());
        // Another file takes its place each time it is opened, as if always rotating. It is
        // made outside the log folder and says nothing new, so only a retry reads it later.
        let next = root.join("next");
        Arc::new(move |path: &Path| {
            if path == bad && failing.load(Ordering::SeqCst) {
                fs::write(&next, line("bad")).unwrap();
                fs::rename(&next, &bad).unwrap();
            }
        })
    });
    let shared = recognition_tests::shared_host(&root, &index);
    association::start_subscription(shared.clone(), index);
    let until = |what: &str, seen: &dyn Fn(&Host) -> bool| {
        let end = Instant::now() + Duration::from_secs(30);
        while !seen(&lock(&shared).unwrap()) {
            assert!(Instant::now() < end, "{what}");
            thread::sleep(Duration::from_millis(20));
        }
    };
    let has = |h: &Host, id: &str| {
        let mut sessions = h.workspace.agent_sessions.iter();
        sessions.any(|s| s.cli_session_id == id)
    };
    let key = bad.to_str().unwrap();
    until("the good log is read", &|h| {
        has(h, "good") && h.recognition.phase == RecognitionPhase::Healthy
    });
    until("the bad one is named", &|h| {
        h.recognition.unread_logs.contains_key(key)
    });
    assert!(!has(&lock(&shared).unwrap(), "bad"));
    failing.store(false, Ordering::SeqCst);
    until("the bad one is read in its turn", &|h| {
        has(h, "bad") && h.recognition.unread_logs.is_empty()
    });
    // The subscription's thread lives as long as this process and keeps its database open.
    let _ = fs::remove_dir_all(root);
}
