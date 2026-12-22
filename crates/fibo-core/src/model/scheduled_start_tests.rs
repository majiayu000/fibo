use super::*;

const TODO: &str = "todo";

fn workspace(due: Option<&str>) -> Workspace {
    let mut w = Workspace {
        scheduled: Some(Default::default()),
        ..Default::default()
    };
    w.spaces.push(Space {
        id: "s".into(),
        name: "s".into(),
        cwd: "/tmp".into(),
    });
    w.tasks.push(Task {
        id: TODO.into(),
        space: "s".into(),
        title: "t".into(),
        description: String::new(),
        acceptance: vec![],
        agent: Agent::Claude,
    });
    w.task_logs.entry(TODO.into()).or_default().due = due.map(Into::into);
    w
}
fn with(cwd: &str) -> Option<TaskStart> {
    Some(TaskStart {
        agent: Agent::Codex,
        cwd: cwd.into(),
    })
}

#[test]
fn it_needs_a_day_ahead_a_folder_and_a_todo_nobody_is_on() {
    let w = workspace(Some("2030-06-03"));
    let at = task_due::moment("2030-06-03", START_HOUR).unwrap();
    let t = fibo_platform::clock::local(at);
    assert_eq!((t.month, t.day, t.hour, t.minute), (6, 3, 9, 0));
    assert_eq!(w.start_offer(TODO, at - 1), Some(at));
    assert_eq!(w.start_offer(TODO, at), None, "its moment has passed");
    assert_eq!(workspace(None).start_offer(TODO, 0), None);
    let mut old = w.clone();
    old.scheduled = None;
    assert_eq!(old.start_offer(TODO, 0), None, "a host from before it");
    let mut done = w.clone();
    done.task_outcomes.insert(TODO.into(), Outcome::Completed);
    assert_eq!(done.start_offer(TODO, 0), None);
    let mut relative = w.clone();
    assert!(
        relative
            .start_when_due(TODO.into(), with("src"), 5)
            .is_err()
    );
    assert!(relative.scheduled_for(TODO).is_none(), "off by default");
}

#[test]
fn it_says_what_will_run_and_a_missed_one_reads_as_a_question() {
    let mut w = workspace(Some("2030-06-03"));
    let at = task_due::moment("2030-06-03", START_HOUR).unwrap();
    let here = std::env::temp_dir();
    w.start_when_due(TODO.into(), with(&here.to_string_lossy()), at - 3600)
        .unwrap();
    let words = |w: &Workspace, now| w.scheduled_for(TODO).unwrap().words(now);
    assert_eq!(words(&w, at - 3600), "今天 09:00 用 Codex 开工");
    assert!(w.start_missed_task(TODO, at).is_err(), "nothing was missed");
    let entry = w.scheduled.as_mut().unwrap().get_mut(TODO).unwrap();
    entry.step = Step::Waiting {
        hold: Some(Hold::Missed),
        again: 0,
        tried: None,
    };
    assert!(entry.missed());
    assert!(words(&w, at + 9_000).starts_with("错过了 06-03 09:00"));
    w.start_missed_task(TODO, at + 9_000).unwrap();
    assert_eq!(w.scheduled_for(TODO).unwrap().due, at + 9_000);
}
