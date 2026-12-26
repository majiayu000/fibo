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
fn the_offer_expires_at_the_hosts_nine_in_either_direction() {
    let mut w = workspace(Some("2030-06-03"));
    let here = task_due::moment("2030-06-03", START_HOUR).unwrap();
    // An older host can have a due day and a schedule without sending an offer.
    let mut old = serde_json::to_value(&w).unwrap();
    old.as_object_mut().unwrap().remove("due_start_times");
    w = serde_json::from_value(old).unwrap();
    assert_eq!(w.shown_start_offer(TODO, here - 1), None);

    // Feed the window the same date with two other machines' Unix deadlines.
    let earlier = here - 12 * 3600;
    let later = here + 12 * 3600;
    for there in [earlier, later] {
        w.due_start_times.insert("2030-06-03".into(), there);
        assert_eq!(w.shown_start_offer(TODO, there - 1), Some(there));
        assert_eq!(w.shown_start_offer(TODO, there), None);
        assert_eq!(
            w.shown_start_offer(TODO, here),
            (there > here).then_some(there)
        );
    }
    // The host recomputes on save. Even an offer still shown cannot overrule it.
    let folder = std::env::temp_dir();
    assert!(
        w.start_when_due(TODO.into(), with(&folder.to_string_lossy()), here)
            .is_err()
    );
    assert!(w.scheduled_for(TODO).is_none());
    w.start_when_due(TODO.into(), with(&folder.to_string_lossy()), here - 1)
        .unwrap();
    assert_eq!(w.scheduled_for(TODO).unwrap().due, here);
}

#[test]
fn waiting_and_missed_starts_show_the_hosts_calendar_across_midnight() {
    let mut w = workspace(Some("2030-06-03"));
    let when = w.remote_start_time(TODO, "far").unwrap();
    assert_eq!(when, "2030-06-03 09:00（far 时间）");
    let here = task_due::moment("2030-06-03", START_HOUR).unwrap();
    w.start_when_due(
        TODO.into(),
        with(&std::env::temp_dir().to_string_lossy()),
        here - 1,
    )
    .unwrap();
    let entry = w.scheduled.as_mut().unwrap().get_mut(TODO).unwrap();
    entry.due = here - 12 * 3600;
    assert_eq!(
        entry
            .start_words(entry.due - 60, Some(when.clone()), |agent| {
                assert_eq!(agent, Agent::Codex);
                "Far CLI".into()
            })
            .unwrap(),
        format!("{when} 用 Far CLI 开工")
    );
    entry.step = Step::Waiting {
        hold: Some(Hold::Missed),
        again: 0,
        tried: None,
    };
    let missed = entry
        .start_words(here, Some(when.clone()), |_| unreachable!())
        .unwrap();
    assert!(
        missed.starts_with(&format!("错过了 {when} 的开工")),
        "{missed}"
    );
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
