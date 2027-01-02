use super::*;

fn todo_with_steps() -> Workspace {
    let mut w = fibo_core::sample::every_state();
    w.task_steps = Some(Default::default());
    let by = |id: &str| StepChange::By(Some(id.into()));
    let after = |step: &str| {
        StepChange::After(vec![StepRef {
            task: "task".into(),
            step: step.into(),
        }])
    };
    changed(&mut w, "部署", vec![by("review")]);
    changed(&mut w, "实测", vec![by("running"), after("部署")]);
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
    let now = time::now();
    assert!(changed(&mut w, "部署", vec![]).is_empty(), "not done yet");
    let text = render(&w, &flows(&w, now), false);
    assert!(
        text.contains("2 步做好 0 步") && text.contains("等前面：部署"),
        "{text}"
    );
    let next = changed(
        &mut w,
        "部署",
        vec![StepChange::Mark(StepMark::Done {
            said: "新版已就绪".into(),
            left: Some("竖拍视频".into()),
        })],
    );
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

fn changed(w: &mut Workspace, name: &str, changes: Vec<StepChange>) -> Vec<String> {
    let before = w.clone();
    let on = StepRef {
        task: "task".into(),
        step: name.into(),
    };
    w.edit(Edit::SetTaskStep {
        task: on.task.clone(),
        step: on.step.clone(),
        from: None,
        changes,
        ways: vec![],
    })
    .unwrap();
    freed(&before, w, &on, time::now())
        .into_iter()
        .map(|(_, step)| step.at.name.clone())
        .collect()
}

fn finish(said: &str) -> StepChange {
    StepChange::Mark(StepMark::Done {
        said: said.into(),
        left: None,
    })
}

#[test]
fn revising_a_finished_step_does_not_dispatch_its_followers_again() {
    let mut w = todo_with_steps();
    assert_eq!(changed(&mut w, "部署", vec![finish("就绪")]), ["实测"]);
    assert!(changed(&mut w, "部署", vec![finish("补充证据")]).is_empty());
    assert!(changed(&mut w, "部署", vec![StepChange::By(None)]).is_empty());
    changed(&mut w, "部署", vec![StepChange::Mark(StepMark::Open)]);
    assert_eq!(changed(&mut w, "部署", vec![finish("重新部署")]), ["实测"]);
}

#[test]
fn lifting_a_dependency_keeps_other_waits_in_place() {
    let mut w = todo_with_steps();
    let after = StepChange::After(named_steps(&w, "task", "部署").unwrap());
    for (name, hold) in [
        ("预算", StepChange::Mark(StepMark::Asks("同意吗".into()))),
        ("验收", StepChange::Mark(StepMark::Waits("等审批".into()))),
        ("配置", StepChange::By(Some("waiting".into()))),
    ] {
        changed(&mut w, name, vec![after.clone(), hold]);
    }
    assert_eq!(changed(&mut w, "部署", vec![finish("就绪")]), ["实测"]);
}

#[test]
fn a_fork_opens_both_branches_and_a_join_waits_for_the_last_one() {
    let mut w = todo_with_steps();
    for (name, needs) in [("复核", "部署"), ("发布", "实测,复核")] {
        let after = named_steps(&w, "task", needs).unwrap();
        changed(&mut w, name, vec![StepChange::After(after)]);
    }
    assert_eq!(
        changed(&mut w, "部署", vec![finish("好")]),
        ["实测", "复核"]
    );
    assert!(changed(&mut w, "实测", vec![finish("好")]).is_empty());
    assert_eq!(changed(&mut w, "复核", vec![finish("好")]), ["发布"]);
    assert!(changed(&mut w, "实测", vec![finish("更新")]).is_empty());
}

#[test]
fn a_follower_in_another_todo_is_also_named_only_once() {
    let mut w = todo_with_steps();
    let mut other = w.tasks[0].clone();
    other.id = "other".into();
    w.tasks.push(other);
    w.edit(Edit::SetTaskStep {
        task: "other".into(),
        step: "文档".into(),
        from: None,
        changes: vec![StepChange::After(
            named_steps(&w, "other", "task/部署").unwrap(),
        )],
        ways: vec![],
    })
    .unwrap();
    let mut next = changed(&mut w, "部署", vec![finish("就绪")]);
    next.sort();
    assert_eq!(next, ["实测", "文档"]);
    assert!(changed(&mut w, "部署", vec![finish("补充")]).is_empty());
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
    assert_eq!(
        mark_of(&["--ask", "a"]).unwrap(),
        Some(StepMark::Asks("a".into()))
    );
    assert_eq!(
        mark_of(&["--wait", "b"]).unwrap(),
        Some(StepMark::Waits("b".into()))
    );
    assert!(mark_of(&["--wait", "a", "--done", "b"]).is_err());
    assert!(mark_of(&["--left", "a"]).is_err());
}
