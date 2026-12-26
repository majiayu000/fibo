use super::*;

fn on(task: &str, step: &str) -> StepRef {
    StepRef {
        task: task.into(),
        step: step.into(),
    }
}
fn set(w: &mut Workspace, step: &str, changes: Vec<StepChange>) -> Result<(), String> {
    w.edit(Edit::SetTaskStep {
        task: "task".into(),
        step: step.into(),
        from: None,
        changes,
    })
    .map(|_| ())
}
/// The sample's one todo and a second one, no steps yet.
fn two_todos() -> Workspace {
    let mut w = crate::sample::every_state();
    w.task_steps = Some(Default::default());
    let mut other = w.tasks[0].clone();
    other.id = "other".into();
    w.tasks.push(other);
    w
}

#[test]
fn writing_one_part_of_a_step_leaves_the_others() {
    let mut w = two_todos();
    set(&mut w, "查原因", vec![]).unwrap();
    set(
        &mut w,
        " 修好 ",
        vec![
            StepChange::By(Some("running".into())),
            StepChange::After(vec![on("task", "查原因"), on("task", "查原因")]),
        ],
    )
    .unwrap();
    set(
        &mut w,
        "修好",
        vec![StepChange::Mark(StepMark::Waits(" 批准 ".into()))],
    )
    .unwrap();
    let step = w.step(&on("task", "修好")).unwrap();
    assert_eq!(step.after, [on("task", "查原因")], "named once");
    assert_eq!(step.mark, StepMark::Waits("批准".into()));
    let by = step.by.as_ref().unwrap();
    assert_eq!((by.id.as_str(), by.title.is_empty()), ("running", false));
    assert_eq!(w.steps("task").len(), 2, "set again is the same step");

    set(&mut w, "修好", vec![StepChange::By(None)]).unwrap();
    let step = w.step(&on("task", "修好")).unwrap();
    assert_eq!(step.by, None);
    assert_eq!(step.mark, StepMark::Waits("批准".into()));
}

#[test]
fn steps_never_wait_for_each_other_in_a_circle() {
    let mut w = two_todos();
    set(&mut w, "一", vec![]).unwrap();
    set(
        &mut w,
        "二",
        vec![StepChange::After(vec![on("task", "一")])],
    )
    .unwrap();
    w.edit(Edit::SetTaskStep {
        task: "other".into(),
        step: "三".into(),
        from: None,
        changes: vec![StepChange::After(vec![on("task", "二")])],
    })
    .unwrap();
    let before = w.task_steps.clone();
    for name in ["一", "二", "三"] {
        let task = if name == "三" { "other" } else { "task" };
        let circle = set(&mut w, "一", vec![StepChange::After(vec![on(task, name)])]);
        assert!(circle.is_err(), "一 after {name}");
    }
    assert!(
        set(
            &mut w,
            "一",
            vec![StepChange::After(vec![on("task", "没有")])]
        )
        .is_err()
    );
    assert_eq!(w.task_steps, before, "a refused write changes nothing");
}

#[test]
fn a_step_taken_off_is_waited_for_no_more_anywhere() {
    let mut w = two_todos();
    set(&mut w, "一", vec![]).unwrap();
    w.edit(Edit::SetTaskStep {
        task: "other".into(),
        step: "二".into(),
        from: None,
        changes: vec![StepChange::After(vec![on("task", "一")])],
    })
    .unwrap();
    let gone = Edit::RemoveTaskStep {
        task: "task".into(),
        step: "一".into(),
    };
    w.edit(gone.clone()).unwrap();
    assert!(w.steps("task").is_empty());
    assert!(w.step(&on("other", "二")).unwrap().after.is_empty());
    assert!(w.edit(gone).is_err(), "it is not there twice");
}

#[test]
fn names_and_words_that_would_not_read_back_are_refused() {
    let mut w = two_todos();
    let long = "长".repeat(STEP_NAME_LIMIT + 1);
    for name in [
        "",
        "  ",
        "a,b",
        "a，b",
        "a/b",
        "a\nb",
        "None",
        long.as_str(),
    ] {
        assert!(set(&mut w, name, vec![]).is_err(), "{name:?}");
    }
    let done = |said: &str, left: Option<&str>| {
        vec![StepChange::Mark(StepMark::Done {
            said: said.into(),
            left: left.map(Into::into),
        })]
    };
    assert!(set(&mut w, "测", done(" ", None)).is_err());
    assert!(set(&mut w, "测", done("好", Some(""))).is_err());
    assert!(set(&mut w, "测", done(&"长".repeat(STEP_WORDS_LIMIT + 1), None)).is_err());
    assert!(w.steps("task").is_empty());
    assert!(set(&mut w, "测", done("好", None)).is_ok());
    let nobody = set(&mut w, "测", vec![StepChange::By(Some("nobody".into()))]);
    assert!(nobody.is_err());
}

/// A window reads an older host's workspace, and a newer host's with a mark it has no word
/// for, without losing the rest of it.
#[test]
fn other_builds_workspaces_still_read() {
    let mut w = two_todos();
    set(&mut w, "一", vec![]).unwrap();
    set(&mut w, "二", vec![]).unwrap();
    let mut json = serde_json::to_value(&w).unwrap();
    json["task_steps"]["task"][0]["mark"] = serde_json::json!({ "Brews": "茶" });
    let read: Workspace = serde_json::from_value(json.clone()).unwrap();
    let names: Vec<_> = read.steps("task").iter().map(|s| &*s.name).collect();
    assert_eq!(names, ["二"]);
    json.as_object_mut().unwrap().remove("task_steps");
    let old: Workspace = serde_json::from_value(json).unwrap();
    assert_eq!(
        old.task_steps, None,
        "a host without steps is not one with none"
    );
}
