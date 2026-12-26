use super::*;

fn todo_with_steps() -> Workspace {
    let mut w = fibo_core::sample::every_state();
    w.task_steps = Some(Default::default());
    let set = |w: &mut Workspace, step: &str, changes| {
        w.edit(Edit::SetTaskStep {
            task: "task".into(),
            step: step.into(),
            from: None,
            changes,
        })
        .unwrap()
    };
    let by = |id: &str| StepChange::By(Some(id.into()));
    let after = |step: &str| {
        StepChange::After(vec![StepRef {
            task: "task".into(),
            step: step.into(),
        }])
    };
    set(&mut w, "部署", vec![by("review")]);
    set(&mut w, "实测", vec![by("running"), after("部署")]);
    w
}

#[test]
fn a_conversation_is_named_by_id_title_or_terminal() {
    let w = todo_with_steps();
    let running = w.agent_sessions.iter().find(|s| s.id == "running").unwrap();
    for needle in ["running", &running.cli_session_id, "pty-running"] {
        assert_eq!(named_session(&w, needle).unwrap(), "running", "{needle}");
    }
    let renamed = w.agent_sessions.iter().find(|s| s.id == "renamed").unwrap();
    let title = w.session_title(renamed);
    assert_eq!(named_session(&w, &title).unwrap(), "renamed");
    assert!(named_session(&w, "").is_err(), "not the first one there is");
    assert!(named_session(&w, "没有这个").is_err());
}

#[test]
fn names_after_a_slash_are_in_another_todo() {
    let w = todo_with_steps();
    let here = |names| named_steps(&w, "task", names).unwrap();
    assert_eq!(here("none"), []);
    let names: Vec<_> = here("部署，实测").into_iter().map(|s| s.step).collect();
    assert_eq!(names, ["部署", "实测"]);
    let title = &w.tasks[0].title;
    let elsewhere = named_steps(&w, "other", &format!("{title}/部署")).unwrap();
    assert_eq!(elsewhere[0].task, "task");
    assert!(named_steps(&w, "task", "没有的待办/部署").is_err());
}

#[test]
fn finishing_a_step_names_who_can_go_on() {
    let mut w = todo_with_steps();
    let on = StepRef {
        task: "task".into(),
        step: "部署".into(),
    };
    let now = time::now();
    assert!(freed(&w, &on, now).is_empty(), "not done yet");
    let text = render(&w, &flows(&w, now), false);
    assert!(
        text.contains("2 步做好 0 步") && text.contains("等前面：部署"),
        "{text}"
    );
    w.edit(Edit::SetTaskStep {
        task: "task".into(),
        step: "部署".into(),
        from: None,
        changes: vec![StepChange::Mark(StepMark::Done {
            said: "新版已就绪".into(),
            left: Some("竖拍视频".into()),
        })],
    })
    .unwrap();
    let next: Vec<_> = freed(&w, &on, now)
        .into_iter()
        .map(|(_, s)| s.at.name.clone())
        .collect();
    assert_eq!(next, ["实测"]);
    let text = render(&w, &flows(&w, now), false);
    assert!(
        text.contains("做好了：新版已就绪（没做到：竖拍视频）"),
        "{text}"
    );
    let json = flow_json(&w, &flows(&w, now)[0]);
    assert_eq!(json["done"], 1);
    assert_eq!(json["steps"][1]["after"][0]["done"], true);
    assert_eq!(json["steps"][1]["state"], "running");
}

#[test]
fn one_mark_at_a_time() {
    let cmd = command("step").unwrap();
    let mark_of = |flags: &[&str]| {
        let args = ["set", "一"].iter().chain(flags).map(|s| s.to_string());
        let runtime = ["--runtime".to_owned(), "/nowhere".to_owned()];
        mark(&Args::parse(args.chain(runtime), cmd).unwrap())
    };
    assert_eq!(mark_of(&[]).unwrap(), None);
    assert_eq!(mark_of(&["--open"]).unwrap(), Some(StepMark::Open));
    assert!(mark_of(&["--wait", "a", "--done", "b"]).is_err());
    assert!(mark_of(&["--left", "a"]).is_err());
}
