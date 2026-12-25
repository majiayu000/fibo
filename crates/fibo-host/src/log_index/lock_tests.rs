use super::*;
use fibo_core::content::Turn;
use std::io::Write;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("fibo-lock-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("logs")).unwrap();
        Self(dir.canonicalize().unwrap())
    }
    fn index(&self) -> Index {
        Index::open(&self.0, vec![(Agent::Codex, self.0.join("logs"))]).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_second_failed_write_rolls_back_the_whole_log_batch_and_its_checkpoint() {
    let f = Fixture::new();
    let mut index = f.index();
    index.initialize().unwrap();
    index.reset_checkpoint(10).unwrap();
    let paths = ["first", "second"].map(|id| {
        let path = f.0.join(format!("logs/{id}.jsonl"));
        fs::write(
            &path,
            format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"/tmp\"}}}}\n"
            ),
        )
        .unwrap();
        path
    });
    let progress = |i: &Index| {
        i.db.query_row(
            "SELECT event_id,(SELECT count(*) FROM log_files),(SELECT count(*) FROM session_content) FROM log_index WHERE id=1",
            [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)),
        ).unwrap()
    };
    index
        .db
        .execute_batch(
            "CREATE TEMP TRIGGER fail_second AFTER INSERT ON log_files
         WHEN (SELECT count(*) FROM log_files)=2 BEGIN SELECT RAISE(ABORT,'second log'); END;",
        )
        .unwrap();
    let failed = index.update_many(paths.clone(), 11).unwrap_err();
    assert!(failed.to_string().contains("second log"), "{failed}");
    index.flush().unwrap();
    assert_eq!(progress(&index), (10, 0, 0));
    for path in &paths {
        assert!(index.card(path.to_str().unwrap()).unwrap().is_none());
    }
    index.db.execute_batch("DROP TRIGGER fail_second").unwrap();
    assert_eq!(index.update_many(paths, 11).unwrap().len(), 2);
    index.flush().unwrap();
    assert_eq!(progress(&index), (11, 2, 2));
}

fn claude_user(cli_id: &str, text: &str, at: u64) -> String {
    serde_json::json!({
        "type": "user",
        "sessionId": cli_id,
        "cwd": "/work",
        "timestamp": at,
        "entrypoint": "cli",
        "userType": "external",
        "message": { "content": text }
    })
    .to_string()
}

#[test]
fn readers_and_other_writers_do_not_block_during_phase1_disk_read() {
    let f = Fixture::new();
    let slow = f.0.join("logs/slow.jsonl");
    let other = f.0.join("logs/other.jsonl");
    let now = fibo_core::content::now();
    fs::write(&slow, format!("{}\n", claude_user("slow-id", "first", now))).unwrap();
    fs::write(
        &other,
        format!("{}\n", claude_user("other-id", "hello", now)),
    )
    .unwrap();

    let mut index = Index::open(&f.0, vec![(Agent::Claude, f.0.join("logs"))]).unwrap();
    index.initialize().unwrap();
    index.update_many([slow.clone(), other.clone()], 1).unwrap();

    // Append a second prompt to `slow` so `update_many` enters Phase 1 disk reading.
    fs::OpenOptions::new()
        .append(true)
        .open(&slow)
        .unwrap()
        .write_all(format!("{}\n", claude_user("slow-id", "second", now + 1)).as_bytes())
        .unwrap();

    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(std::sync::Mutex::new(release_rx));
    let fired = Arc::new(AtomicBool::new(false));
    let target = slow.clone();
    index.on_phase1_read = Some(Arc::new(move |path| {
        if path == target && !fired.swap(true, Ordering::SeqCst) {
            entered_tx.send(()).unwrap();
            let _ = release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5));
        }
    }));

    let reader = index.fork_current().unwrap();
    let slow_path = slow.clone();
    let worker = std::thread::spawn(move || {
        let updated = index.update_many([slow_path], 2).unwrap();
        (index, updated)
    });

    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("worker must reach Phase 1");

    // While `worker` is paused inside Phase 1, concurrent reads AND a write on another
    // log must complete immediately without blocking on `Index::gate`.
    let slow_key = slow.to_string_lossy().into_owned();
    let other_key = other.to_string_lossy().into_owned();
    assert!(reader
        .card_for(Agent::Claude, "slow-id", &slow_key)
        .unwrap()
        .is_some());
    assert!(reader
        .card_for(Agent::Claude, "other-id", &other_key)
        .unwrap()
        .is_some());
    assert_eq!(
        reader.paths_for(Agent::Claude, "slow-id").unwrap(),
        [slow_key.as_str()]
    );
    assert_eq!(reader.cached_since(0).unwrap().len(), 2);
    // First-read files were written through immediately, so nothing is dirty yet;
    // the call itself must still return immediately without waiting on Phase 1.
    assert!(reader.flush_due().is_none());

    // A concurrent hook write on `other` also proceeds without waiting for `slow`'s Phase 1.
    let facts = fibo_core::protocol::HookFacts {
        question: Some(("Approve other?".into(), vec!["Yes".into(), "No".into()])),
        ..Default::default()
    };
    reader
        .hook(
            Agent::Claude,
            "other-id",
            &other_key,
            "PermissionRequest",
            &facts,
        )
        .unwrap();
    let other_card = reader
        .card_for(Agent::Claude, "other-id", &other_key)
        .unwrap()
        .unwrap();
    assert_eq!(other_card.turn, Turn::Waiting);
    assert_eq!(other_card.waiting, "Approve other?");

    // Release Phase 1 and verify both updates landed cleanly.
    release_tx.send(()).unwrap();
    let (index, updated) = worker.join().unwrap();
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].path, slow_key);
    let slow_card = index
        .card_for(Agent::Claude, "slow-id", &slow_key)
        .unwrap()
        .unwrap();
    assert_eq!(slow_card.asks.len(), 2);
    assert_eq!(slow_card.asks[1].text, "second");
    let other_after = index
        .card_for(Agent::Claude, "other-id", &other_key)
        .unwrap()
        .unwrap();
    assert_eq!(other_after.turn, Turn::Waiting);
}

#[test]
fn concurrent_amend_on_same_path_during_phase1_is_not_clobbered() {
    let f = Fixture::new();
    let same = f.0.join("logs/same.jsonl");
    let now = fibo_core::content::now();
    fs::write(&same, format!("{}\n", claude_user("same-id", "start", now))).unwrap();

    let mut index = Index::open(&f.0, vec![(Agent::Claude, f.0.join("logs"))]).unwrap();
    index.initialize().unwrap();
    index.update_many([same.clone()], 1).unwrap();

    // Append a neutral system/progress line so `update_many` reads new bytes from `same`
    // without ending a waiting prompt.
    let note = serde_json::json!({
        "type": "progress",
        "sessionId": "same-id",
        "timestamp": now + 1,
        "data": {"type": "hook_progress"}
    });
    fs::OpenOptions::new()
        .append(true)
        .open(&same)
        .unwrap()
        .write_all(format!("{note}\n").as_bytes())
        .unwrap();

    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(std::sync::Mutex::new(release_rx));
    let fired = Arc::new(AtomicBool::new(false));
    index.on_phase1_read = Some(Arc::new(move |_| {
        if !fired.swap(true, Ordering::SeqCst) {
            entered_tx.send(()).unwrap();
            let _ = release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5));
        }
    }));

    let hook_index = index.fork_current().unwrap();
    let same_path = same.clone();
    let worker = std::thread::spawn(move || {
        index.update_many([same_path], 2).unwrap();
        index
    });

    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("worker must reach Phase 1");

    // Mutate the EXACT SAME path while Phase 1 holds a stale pre-hook snapshot.
    let key = same.to_string_lossy().into_owned();
    let facts = fibo_core::protocol::HookFacts {
        question: Some(("Keep me?".into(), vec!["Allow".into()])),
        ..Default::default()
    };
    hook_index
        .hook(Agent::Claude, "same-id", &key, "PermissionRequest", &facts)
        .unwrap();

    release_tx.send(()).unwrap();
    let index = worker.join().unwrap();

    // Phase 2 must have detected the concurrent write via WriteLog and preserved the hook.
    let card = index
        .card_for(Agent::Claude, "same-id", &key)
        .unwrap()
        .unwrap();
    assert_eq!(card.turn, Turn::Waiting);
    assert_eq!(card.waiting, "Keep me?");
}

#[test]
fn cached_since_linear_merge_handles_updates_removals_and_additions() {
    let f = Fixture::new();
    let index = f.index();
    let tx = index.db.unchecked_transaction().unwrap();
    for n in 0..500i64 {
        tx.execute(
            "INSERT INTO log_files VALUES(?1,'codex',1,?2,100,x'',0,?3,'/work',?4)",
            params![format!("db-{n}"), n, format!("cli-{n}"), 1000 + n],
        )
        .unwrap();
    }
    tx.commit().unwrap();

    {
        let mut held = index.gate.write().unwrap();
        let now = std::time::Instant::now();
        // 1. Existing DB row updated in memory with newer timestamp and new cli_id.
        held.entries.insert(
            "db-10".into(),
            Entry {
                runtime: Agent::Codex,
                cursor: Cursor {
                    identity: Some(("cli-10-new".into(), "/new".into())),
                    updated: 2500,
                    ..Cursor::default()
                },
                parser: crate::content::Parser::default(),
                dirty: Some(now),
                subagents: None,
                used: now,
            },
        );
        // 2. Existing DB row moved below `since` in memory: must be excluded.
        held.entries.insert(
            "db-450".into(),
            Entry {
                runtime: Agent::Codex,
                cursor: Cursor {
                    identity: Some(("cli-450".into(), "/work".into())),
                    updated: 900,
                    ..Cursor::default()
                },
                parser: crate::content::Parser::default(),
                dirty: Some(now),
                subagents: None,
                used: now,
            },
        );
        // 3. Held-only entry above `since`: must be included.
        held.entries.insert(
            "mem-new".into(),
            Entry {
                runtime: Agent::Claude,
                cursor: Cursor {
                    identity: Some(("cli-mem".into(), "/mem".into())),
                    updated: 2600,
                    ..Cursor::default()
                },
                parser: crate::content::Parser::default(),
                dirty: Some(now),
                subagents: None,
                used: now,
            },
        );
        // 4. Held-only entry below `since`: must not be included.
        held.entries.insert(
            "mem-old".into(),
            Entry {
                runtime: Agent::Claude,
                cursor: Cursor {
                    identity: Some(("cli-mem-old".into(), "/mem".into())),
                    updated: 500,
                    ..Cursor::default()
                },
                parser: crate::content::Parser::default(),
                dirty: Some(now),
                subagents: None,
                used: now,
            },
        );
        // 5. Held entry with identity=None: DB row stays untouched.
        held.entries.insert(
            "db-490".into(),
            Entry {
                runtime: Agent::Codex,
                cursor: Cursor {
                    identity: None,
                    updated: 10,
                    ..Cursor::default()
                },
                parser: crate::content::Parser::default(),
                dirty: Some(now),
                subagents: None,
                used: now,
            },
        );
    }

    let got = index.cached_since(1400).unwrap();
    // DB rows 400..500 (100 rows) - db-450 (moved below 1400) + db-10 (moved to 2500) + mem-new (2600) = 101 rows.
    assert_eq!(got.len(), 101);
    assert!(!got.iter().any(|t| t.path == "db-450"));
    assert!(!got.iter().any(|t| t.path == "mem-old"));
    let db10 = got.iter().find(|t| t.path == "db-10").unwrap();
    assert_eq!(
        (db10.cli_id.as_str(), db10.cwd.as_str(), db10.updated),
        ("cli-10-new", "/new", 2500)
    );
    let db490 = got.iter().find(|t| t.path == "db-490").unwrap();
    assert_eq!(db490.updated, 1490);
    assert!(got.iter().any(|t| t.path == "mem-new" && t.updated == 2600));
}

#[test]
fn child_logs_keeps_the_newest_across_parents() {
    let f = Fixture::new();
    let index = f.index();
    let now = fibo_core::content::now() as i64;
    let tx = index.db.unchecked_transaction().unwrap();
    for n in 0..100i64 {
        let (parent, updated) = if n % 2 == 0 {
            ("p1", now - 200 + n)
        } else {
            ("p2", now - 200 + n)
        };
        let path = format!("child-{n:03}.jsonl");
        tx.execute(
            "INSERT INTO log_files VALUES(?1,'codex',1,?2,10,x'',0,?3,'/work',?4)",
            params![path, n, format!("c-{n}"), updated],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO subagent_links VALUES(?1,?2,'sub','Running','',?3)",
            params![path, parent, updated],
        )
        .unwrap();
    }
    tx.commit().unwrap();

    assert!(index.child_logs(&[], 5).unwrap().is_empty());
    assert!(index
        .child_logs(&[(Agent::Codex, "p1".into())], 0)
        .unwrap()
        .is_empty());

    let single = index.child_logs(&[(Agent::Codex, "p1".into())], 3).unwrap();
    assert_eq!(
        single,
        ["child-098.jsonl", "child-096.jsonl", "child-094.jsonl"]
    );

    let multi = index
        .child_logs(
            &[(Agent::Codex, "p1".into()), (Agent::Codex, "p2".into())],
            5,
        )
        .unwrap();
    assert_eq!(
        multi,
        [
            "child-099.jsonl",
            "child-098.jsonl",
            "child-097.jsonl",
            "child-096.jsonl",
            "child-095.jsonl",
        ]
    );
    // Its own read joins one already open.
    let both = [(Agent::Codex, "p1".into()), (Agent::Codex, "p2".into())];
    let open = index.db.unchecked_transaction().unwrap();
    assert_eq!(index.child_logs(&both, 5).unwrap(), multi);
    drop(open);
    // Asked for every parent on every log line: it must not make a table to sort in.
    let mut program = index.db.prepare(&format!("EXPLAIN {CHILD_LOGS}")).unwrap();
    let steps: Vec<String> = (program.query_map(params!["p1", 0, "codex"], |r| r.get(1)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(steps.iter().any(|s| s == "SorterOpen"), "{steps:?}");
    assert!(!steps.iter().any(|s| s == "OpenEphemeral"), "{steps:?}");
}
