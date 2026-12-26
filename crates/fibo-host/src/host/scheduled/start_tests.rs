//! 到期自动开工 against the held clock of `tests.rs` and a real store.
use super::tests::*;
use super::*;
use fibo_core::model::{Edit, Outcome, Task};

/// A todo due tomorrow and ticked for Codex in `folder()`, its moment, and the store's folder.
fn ticked() -> (Shared, PathBuf, u64) {
    let (shared, root) = stopped(&[]);
    let due = {
        let mut host = lock(&shared).unwrap();
        let mut next = host.workspace.clone();
        for edit in [
            Edit::AddTask(Task {
                id: "todo".into(),
                space: "s".into(),
                title: "清理旧日志".into(),
                description: String::new(),
                acceptance: vec![],
                agent: Agent::Claude,
            }),
            Edit::SetTaskDue {
                task: "todo".into(),
                due: Some(day_from_now(1)),
            },
            Edit::StartTaskWhenDue {
                task: "todo".into(),
                start: Some(with(&folder())),
            },
        ] {
            next.edit(edit).unwrap();
        }
        let due = next.scheduled_for("todo").unwrap().due;
        host.commit(next).unwrap();
        due
    };
    (shared, root, due)
}
/// A real folder on every system: `/tmp` is not one on Windows.
fn folder() -> String {
    std::env::temp_dir().display().to_string()
}
fn with(cwd: &str) -> TaskStart {
    TaskStart {
        agent: Agent::Codex,
        cwd: cwd.into(),
    }
}
fn day_from_now(days: u64) -> String {
    let t = fibo_platform::clock::local(fibo_core::time::now() + days * 86_400);
    format!("{:04}-{:02}-{:02}", t.year, t.month, t.day)
}
fn edit(shared: &Shared, edit: Edit) {
    let mut host = lock(shared).unwrap();
    let mut next = host.workspace.clone();
    next.edit(edit).unwrap();
    host.commit(next).unwrap();
}
fn missed(shared: &Shared) -> bool {
    let host = lock(shared).unwrap();
    host.workspace.scheduled_for("todo").unwrap().missed()
}

#[test]
fn the_hosts_due_times_survive_whole_and_incremental_replies() {
    use fibo_core::workspace_delta::{apply, diff};

    let (shared, root, due) = ticked();
    edit(
        &shared,
        Edit::StartTaskWhenDue {
            task: "todo".into(),
            start: None,
        },
    );
    let snapshot = || lock(&shared).unwrap().snapshot();
    let (first, index) = diff(snapshot(), None, true).unwrap();
    let held = apply(first, None).unwrap();
    assert_eq!(held.workspace.shown_start_offer("todo", due - 1), Some(due));
    assert!(lock(&shared).unwrap().workspace.due_start_times.is_empty());

    edit(
        &shared,
        Edit::SetTaskDue {
            task: "todo".into(),
            due: Some(day_from_now(3)),
        },
    );
    let (changed, index) = diff(snapshot(), Some(&index), true).unwrap();
    let held = apply(changed, Some(&held)).unwrap();
    assert_eq!(held.workspace.due_start_times.len(), 1, "old day removed");
    let moved = held.workspace.shown_start_offer("todo", due).unwrap();
    assert!(moved > due);
    assert_eq!(fibo_platform::clock::local(moved).hour, 9);
    edit(
        &shared,
        Edit::SetTaskOutcome {
            id: "todo".into(),
            outcome: Outcome::Completed,
            seen: None,
        },
    );
    let (closed, index) = diff(snapshot(), Some(&index), true).unwrap();
    let held = apply(closed, Some(&held)).unwrap();
    assert_eq!(held.workspace.shown_start_offer("todo", due), None);
    edit(
        &shared,
        Edit::SetTaskDue {
            task: "todo".into(),
            due: None,
        },
    );
    let (cleared, _) = diff(snapshot(), Some(&index), true).unwrap();
    let held = apply(cleared, Some(&held)).unwrap();
    assert!(held.workspace.due_start_times.is_empty());
    gone(shared, root);
}

#[test]
fn it_starts_once_when_its_moment_comes() {
    let (shared, root, due) = ticked();
    let world = Fake::at(due - 5);
    pass(&shared, &world).unwrap();
    assert!(world.sent().is_empty());
    world.now.set(due + 1);
    pass(&shared, &world).unwrap();
    assert_eq!(world.sent(), [format!("todo Codex {}", folder())]);
    assert!(matches!(step(&shared, "todo"), Step::Done { .. }));
    pass(&shared, &world).unwrap();
    let shared = restart(shared, &root, &[]);
    world.now.set(due + 60);
    pass(&shared, &world).unwrap();
    assert_eq!(world.sent().len(), 1);
    gone(shared, root);
}

#[test]
fn a_moment_missed_while_off_or_asleep_is_asked_about_and_never_made_up_for() {
    for off in [true, false] {
        let (mut shared, root, due) = ticked();
        let world = Fake::at(due - 60);
        assert!(pass(&shared, &world).unwrap().is_some());
        if off {
            shared = restart(shared, &root, &[]);
        }
        world.now.set(due + 3600);
        assert_eq!(
            pass(&shared, &world).unwrap(),
            None,
            "only waits for the user"
        );
        assert!(missed(&shared));
        // Days later and another restart: still a question.
        shared = restart(shared, &root, &[]);
        world.now.set(due + 3 * 86_400);
        pass(&shared, &world).unwrap();
        assert!(missed(&shared) && world.sent().is_empty());
        edit(
            &shared,
            Edit::StartMissedTask {
                task: "todo".into(),
            },
        );
        // The edit is stamped with the real clock.
        world.now.set(fibo_core::time::now());
        pass(&shared, &world).unwrap();
        assert_eq!(world.sent().len(), 1);
        gone(shared, root);
    }
}

#[test]
fn a_crash_while_starting_never_starts_a_second_one() {
    for placed in [true, false] {
        let (shared, root, due) = ticked();
        {
            let mut host = lock(&shared).unwrap();
            let mut next = host.workspace.clone();
            let entry = next.scheduled.as_mut().unwrap().get_mut("todo").unwrap();
            entry.step = Step::Acting { at: due };
            let id = entry.start_terminal().unwrap();
            if placed {
                next.terminals.push(terminal_row(&id));
            }
            host.commit(next).unwrap();
        }
        let shared = restart(shared, &root, &[]);
        let world = Fake::at(due + 1);
        pass(&shared, &world).unwrap();
        assert!(world.sent().is_empty());
        match placed {
            true => assert!(matches!(step(&shared, "todo"), Step::Done { .. })),
            false => assert_eq!(dropped(&shared, "todo"), Some(Dropped::Unsure)),
        }
        gone(shared, root);
    }
}

#[test]
fn what_changed_before_the_moment_is_obeyed() {
    let after = |change: &dyn Fn(&Shared)| {
        let (shared, root, due) = ticked();
        change(&shared);
        let world = Fake::at(due + 1);
        pass(&shared, &world).unwrap();
        let sent = world.sent().len();
        let entry = lock(&shared)
            .unwrap()
            .workspace
            .scheduled_for("todo")
            .cloned();
        gone(shared, root);
        (sent, entry)
    };
    let due_on = |shared: &Shared, due: Option<String>| {
        edit(
            shared,
            Edit::SetTaskDue {
                task: "todo".into(),
                due,
            },
        )
    };
    let why = |entry: Option<Scheduled>| match entry.unwrap().step {
        Step::Dropped { why, .. } => why,
        other => panic!("{other:?}"),
    };
    // Unticked, or no due day any more.
    let untick = |s: &Shared| {
        edit(
            s,
            Edit::StartTaskWhenDue {
                task: "todo".into(),
                start: None,
            },
        )
    };
    assert_eq!(after(&untick), (0, None));
    assert_eq!(after(&|s| due_on(s, None)), (0, None));
    // Put off by two days: it moves along.
    let (sent, entry) = after(&|s| due_on(s, Some(day_from_now(3))));
    assert!(sent == 0 && entry.unwrap().waiting());
    let (sent, entry) = after(&|s| {
        edit(
            s,
            Edit::SetTaskOutcome {
                id: "todo".into(),
                outcome: Outcome::Completed,
                seen: None,
            },
        )
    });
    assert_eq!((sent, why(entry)), (0, Dropped::Settled));
    let (sent, entry) = after(&|s| {
        let mut host = lock(s).unwrap();
        let mut next = host.workspace.clone();
        let entry = next.scheduled.as_mut().unwrap().get_mut("todo").unwrap();
        let Work::Start { with, .. } = &mut entry.work else {
            unreachable!()
        };
        with.cwd = "/no/such/folder".into();
        host.commit(next).unwrap();
    });
    assert_eq!((sent, why(entry)), (0, Dropped::NoFolder));
}

#[test]
fn a_start_that_failed_says_so_and_is_not_repeated() {
    let (shared, root, due) = ticked();
    let world = Fake::at(due + 1);
    *world.fails.borrow_mut() = Some(io::Error::other("no pty"));
    pass(&shared, &world).unwrap();
    assert_eq!(dropped(&shared, "todo"), Some(Dropped::Failed));
    world.now.set(due + 90);
    pass(&shared, &world).unwrap();
    assert_eq!(world.sent().len(), 1);
    gone(shared, root);
}

#[test]
fn the_agent_picked_is_handed_the_todo_in_the_folder_picked() {
    let (shared, root, _) = ticked();
    let w = lock(&shared).unwrap().workspace.clone();
    let request = start::request(&w, "todo", &with(&folder()), "due-1".into()).unwrap();
    let Request::LaunchTab {
        launch,
        tab,
        task_to_start,
    } = request
    else {
        panic!()
    };
    let Request::Launch {
        argv, cwd, start, ..
    } = *launch
    else {
        panic!()
    };
    assert_eq!(task_to_start.as_deref(), Some("todo"));
    assert_eq!((tab.space.as_str(), cwd.as_str()), ("s", folder().as_str()));
    assert!(argv.iter().any(|a| a.contains("清理旧日志")), "{argv:?}");
    // The todo names Claude; the user ticked Codex. And nothing is added to its command.
    assert_eq!(start.unwrap().agent, Agent::Codex);
    assert!(!argv.iter().any(|a| a.contains("--no-daemon")));
    gone(shared, root);
}
