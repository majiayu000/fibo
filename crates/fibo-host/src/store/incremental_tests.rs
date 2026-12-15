use super::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

impl Store {
    pub(crate) fn count_commits(&mut self) -> Arc<AtomicUsize> {
        let count = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&count);
        self.0
            .commit_hook(Some(move || {
                counter.fetch_add(1, Ordering::SeqCst);
                false
            }))
            .unwrap();
        count
    }
}

#[test]
fn seen_turns_updates_incrementally_across_add_update_and_remove() {
    let dir = std::env::temp_dir().join(format!("fibo-seen-inc-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let (mut store, initial) = Store::open(&dir).unwrap();
    let mut first = initial.clone();
    first.seen_turns = [
        ("keep".to_string(), "t1".to_string()),
        ("edit".to_string(), "t1".to_string()),
        ("drop".to_string(), "t1".to_string()),
    ]
    .into();
    store.save(&initial, &first).unwrap();

    // Guard that untouched rows are neither deleted nor reinserted during a delta write.
    store
        .0
        .execute_batch(
            "CREATE TEMP TRIGGER no_delete_keep BEFORE DELETE ON seen_turns
             WHEN old.session_id = 'keep'
             BEGIN SELECT RAISE(ABORT, 'untouched seen_turn deleted'); END;
             CREATE TEMP TRIGGER no_reinsert_keep BEFORE INSERT ON seen_turns
             WHEN new.session_id = 'keep'
             BEGIN SELECT RAISE(ABORT, 'untouched seen_turn reinserted'); END;",
        )
        .unwrap();

    let mut second = first.clone();
    second.seen_turns.remove("drop");
    second.seen_turns.insert("edit".into(), "t2".into());
    second.seen_turns.insert("added".into(), "t9".into());
    store.save(&first, &second).unwrap();
    drop(store);

    let (_, reopened) = Store::open(&dir).unwrap();
    assert_eq!(reopened.seen_turns, second.seen_turns);
    assert_eq!(
        reopened.seen_turns.get("keep").map(String::as_str),
        Some("t1")
    );
    assert_eq!(
        reopened.seen_turns.get("edit").map(String::as_str),
        Some("t2")
    );
    assert_eq!(
        reopened.seen_turns.get("added").map(String::as_str),
        Some("t9")
    );
    assert!(!reopened.seen_turns.contains_key("drop"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn nested_multi_tab_layouts_and_scalar_tab_edits_round_trip() {
    use fibo_core::layout::Axis;

    let dir = std::env::temp_dir().join(format!("fibo-layouts-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let (mut store, initial) = Store::open(&dir).unwrap();
    let mut w = initial.clone();
    w.spaces.push(Space {
        id: "s".into(),
        name: "Space".into(),
        cwd: "/tmp".into(),
    });
    w.tasks.push(Task {
        id: "task-1".into(),
        space: "s".into(),
        title: "Default".into(),
        description: String::new(),
        agent: Agent::Codex,
        acceptance: vec![],
    });
    for i in 0..8 {
        w.terminals.push(Terminal {
            id: format!("p{i}"),
            space: "s".into(),
            argv: vec!["/bin/sh".into()],
            cwd: "/tmp".into(),
            pid: None,
            state: ProcessState::Exited,
            exit_code: Some(0),
            error: None,
        });
    }
    let nested_0 = Layout::Split {
        axis: Axis::Right,
        ratio: 4000,
        first: Box::new(Layout::Split {
            axis: Axis::Down,
            ratio: 3000,
            first: Box::new(Layout::Leaf("p0".into())),
            second: Box::new(Layout::Split {
                axis: Axis::Right,
                ratio: 6000,
                first: Box::new(Layout::Leaf("p1".into())),
                second: Box::new(Layout::Leaf("p2".into())),
            }),
        }),
        second: Box::new(Layout::Leaf("p3".into())),
    };
    let nested_1 = Layout::Split {
        axis: Axis::Down,
        ratio: 5000,
        first: Box::new(Layout::Leaf("p4".into())),
        second: Box::new(Layout::Split {
            axis: Axis::Right,
            ratio: 5000,
            first: Box::new(Layout::Leaf("p5".into())),
            second: Box::new(Layout::Leaf("p6".into())),
        }),
    };
    let leaf_2 = Layout::Leaf("p7".into());
    w.tabs = vec![
        Tab {
            id: "tab-0".into(),
            space: "s".into(),
            default_task: None,
            title: "First".into(),
            layout: Some(nested_0.clone()),
        },
        Tab {
            id: "tab-1".into(),
            space: "s".into(),
            default_task: Some("task-1".into()),
            title: "Second".into(),
            layout: Some(nested_1.clone()),
        },
        Tab {
            id: "tab-2".into(),
            space: "s".into(),
            default_task: None,
            title: "Third".into(),
            layout: Some(leaf_2.clone()),
        },
    ];
    store.save(&initial, &w).unwrap();
    drop(store);

    let (mut store, loaded) = Store::open(&dir).unwrap();
    assert_eq!(loaded.tabs, w.tabs);

    // Modifying scalar tab fields (title/default_task) without changing layout must not
    // touch tab_layout_nodes.
    store
        .0
        .execute_batch(
            "CREATE TEMP TRIGGER no_layout_delete BEFORE DELETE ON tab_layout_nodes
             BEGIN SELECT RAISE(ABORT, 'layout rebuilt on scalar tab edit'); END;",
        )
        .unwrap();
    let mut renamed = loaded.clone();
    renamed.tabs[0].title = "Renamed First".into();
    renamed.tabs[0].default_task = Some("task-1".into());
    store.save(&loaded, &renamed).unwrap();
    store
        .0
        .execute_batch("DROP TRIGGER no_layout_delete;")
        .unwrap();

    // Moving a pane across tabs must still delete both changed tabs' layout rows before
    // inserting so UNIQUE(terminal_id) holds.
    let mut moved = renamed.clone();
    moved
        .edit(Edit::MovePane {
            terminal: "p3".into(),
            target: "p7".into(),
            side: Some((Axis::Right, true)),
        })
        .unwrap();
    store.save(&renamed, &moved).unwrap();
    drop(store);

    let (_, reopened) = Store::open(&dir).unwrap();
    assert_eq!(reopened.tabs, moved.tabs);
    assert_eq!(reopened.tabs[0].title, "Renamed First");
    assert_eq!(reopened.tabs[0].default_task.as_deref(), Some("task-1"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn task_criteria_loads_many_tasks_in_order_and_rejects_orphans() {
    let dir = std::env::temp_dir().join(format!("fibo-criteria-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let (mut store, initial) = Store::open(&dir).unwrap();
    let mut w = initial.clone();
    w.spaces.push(Space {
        id: "s".into(),
        name: "Space".into(),
        cwd: "/tmp".into(),
    });
    for t in 0..20 {
        let acceptance = (0..5)
            .map(|c| AcceptanceCriterion {
                id: format!("t{t}-c{c}"),
                description: format!("criterion {c}"),
                evidence: vec![],
            })
            .collect();
        w.tasks.push(Task {
            id: format!("task-{t:02}"),
            space: "s".into(),
            title: format!("Task {t}"),
            description: String::new(),
            agent: Agent::Claude,
            acceptance,
        });
    }
    store.save(&initial, &w).unwrap();
    drop(store);

    let (_, loaded) = Store::open(&dir).unwrap();
    assert_eq!(loaded.tasks, w.tasks);

    // Orphan criterion without a task still fails cleanly.
    let db = Connection::open(dir.join("workbench.sqlite")).unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys=OFF;
         INSERT INTO task_criteria VALUES('missing-task','orphan',0,'desc',NULL);",
    )
    .unwrap();
    drop(db);
    let error = Store::open(&dir).err().expect("orphan criterion must fail");
    assert!(
        error.to_string().contains("criterion has no task"),
        "{error}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn missing_split_child_still_fails_layout_load() {
    use fibo_core::layout::Axis;

    let dir = std::env::temp_dir().join(format!("fibo-bad-layout-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let (mut store, initial) = Store::open(&dir).unwrap();
    let mut w = initial.clone();
    w.spaces.push(Space {
        id: "s".into(),
        name: "Space".into(),
        cwd: "/tmp".into(),
    });
    for id in ["p0", "p1"] {
        w.terminals.push(Terminal {
            id: id.into(),
            space: "s".into(),
            argv: vec!["/bin/sh".into()],
            cwd: "/tmp".into(),
            pid: None,
            state: ProcessState::Exited,
            exit_code: Some(0),
            error: None,
        });
    }
    w.tabs.push(Tab {
        id: "tab".into(),
        space: "s".into(),
        default_task: None,
        title: String::new(),
        layout: Some(Layout::Split {
            axis: Axis::Right,
            ratio: 5000,
            first: Box::new(Layout::Leaf("p0".into())),
            second: Box::new(Layout::Leaf("p1".into())),
        }),
    });
    store.save(&initial, &w).unwrap();
    store
        .0
        .execute(
            "DELETE FROM tab_layout_nodes WHERE tab_id='tab' AND path='0'",
            [],
        )
        .unwrap();
    drop(store);

    let error = Store::open(&dir)
        .err()
        .expect("missing split child must fail load");
    assert!(
        error.to_string().contains("missing first split child"),
        "{error}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
