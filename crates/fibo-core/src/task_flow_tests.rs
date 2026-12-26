use super::*;
use crate::content::now;
use crate::status::TaskState;

fn on(task: &str, step: &str) -> StepRef {
    StepRef {
        task: task.into(),
        step: step.into(),
    }
}
fn done(said: &str) -> StepMark {
    StepMark::Done {
        said: said.into(),
        left: None,
    }
}
fn step(name: &str, by: &str, after: &[&str], mark: StepMark) -> TaskStep {
    TaskStep {
        name: name.into(),
        by: (!by.is_empty()).then(|| StepSession {
            id: by.into(),
            agent: Agent::Claude,
            title: format!("记下时的 {by}"),
        }),
        after: after.iter().map(|s| on("task", s)).collect(),
        mark,
        from: None,
        at: now(),
    }
}
fn with(steps: Vec<TaskStep>) -> Workspace {
    let mut w = crate::sample::every_state();
    w.task_steps = Some([("task".to_owned(), steps)].into());
    w
}
fn states(w: &Workspace) -> Vec<StepState> {
    let flow = flow(w, &w.tasks[0], now()).unwrap();
    flow.steps.iter().map(|s| s.state).collect()
}

#[test]
fn a_step_stands_where_its_conversation_does_unless_something_is_written() {
    use StepMark::{Asks, Open, Waits};
    let w = with(vec![
        step("好了", "running", &[], done("修好")),
        step("在跑", "running", &["好了"], Open),
        step("还早", "running", &["在跑"], Open),
        step("等批准", "review", &[], Waits("差 1 个人批准".into())),
        step("要你定", "review", &[], Asks("花不花？".into())),
        step("问着你", "waiting", &[], Waits("差 1 个人批准".into())),
        step("验收", "review", &[], Open),
        step("没人", "", &[], Open),
        step("早没了", "archived", &[], Open),
    ]);
    use StepState::Session;
    assert_eq!(
        states(&w),
        [
            StepState::Done,
            Session(Status::Running),
            StepState::Behind,
            StepState::Waits,
            StepState::Asks,
            // Whatever it waits for, its conversation goes nowhere before you answer it.
            Session(Status::Waiting),
            Session(Status::Review),
            StepState::Unassigned,
            StepState::Gone,
        ]
    );
    let flow = flow(&w, &w.tasks[0], now()).unwrap();
    assert!(flow.needs_you() && !flow.finished());
    assert!(
        !flow.steps[6].state.needs_you(),
        "a finished turn is read first"
    );
    assert_eq!(flow.steps[8].who(&w).unwrap(), "记下时的 archived");
    assert_eq!(
        flow.steps[1].who(&w).unwrap(),
        w.session_title(flow.steps[1].session.unwrap()),
    );
    assert_eq!(flow.steps[0].line(&w), "修好");
    assert_eq!(flow.steps[3].line(&w), "差 1 个人批准");
}

#[test]
fn a_step_behind_names_the_first_thing_not_done() {
    let w = with(vec![
        step("改", "running", &[], done("修好")),
        step("合并", "running", &["改"], StepMark::Open),
        step("部署", "", &["改", "合并"], StepMark::Open),
        // Written as done although what it waited for never was: it waits for nothing.
        step("顺手做的", "", &["合并"], done("好了")),
    ]);
    let flow = flow(&w, &w.tasks[0], now()).unwrap();
    let behind = |i: usize| flow.steps[i].behind(&w).map(|on| on.step.as_str());
    assert_eq!([0, 1, 2, 3].map(behind), [None, None, Some("合并"), None]);
}

#[test]
fn boxes_stand_after_everything_they_wait_for() {
    use StepMark::Open;
    let mut w = with(vec![
        step("实测", "", &["部署"], Open),
        step("改一", "", &[], Open),
        step("改二", "", &[], Open),
        step("部署", "", &["改一", "改二"], Open),
    ]);
    let mut other = w.tasks[0].clone();
    other.id = "other".into();
    w.tasks.push(other);
    let mut alone = step("第二单", "", &[], Open);
    alone.after = vec![on("task", "部署")];
    (w.task_steps.as_mut().unwrap()).insert("other".into(), vec![alone]);
    use FlowBox::{Elsewhere, Step};
    let columns = |i: usize| flow(&w, &w.tasks[i], now()).unwrap().columns;
    assert_eq!(
        columns(0),
        [vec![Step(1), Step(2)], vec![Step(3)], vec![Step(0)]]
    );
    assert_eq!(
        columns(1),
        [vec![Elsewhere(on("task", "部署"))], vec![Step(0)]],
        "what it waits for elsewhere stands before it"
    );
}

#[test]
fn wires_join_what_really_waits_and_only_once() {
    use FlowBox::Step;
    use StepMark::Open;
    let w = with(vec![
        step("查一", "", &[], Open),
        step("查二", "", &[], Open),
        step("修二", "", &["查二"], Open),
        step("修一", "", &["查一"], Open),
        step("写文案", "", &[], Open),
        // Named again although 修一 already waits for it.
        step("上线", "", &["修一", "修二", "查一", "写文案"], Open),
    ]);
    let flow = flow(&w, &w.tasks[0], now()).unwrap();
    assert_eq!(
        flow.columns,
        [
            vec![Step(0), Step(1)],
            // Beside what it is next to, and what only 上线 waits for right before it.
            vec![Step(3), Step(2), Step(4)],
            vec![Step(5)],
        ]
    );
    let mut wires = flow.wires.clone();
    wires.sort_by_key(|(_, to)| *to);
    assert_eq!(
        wires,
        [
            (Step(1), 2),
            (Step(0), 3),
            (Step(3), 5),
            (Step(2), 5),
            (Step(4), 5),
        ]
    );
}

/// The user closing a todo as done frees what waited for it, even when nobody wrote its
/// last step down.
#[test]
fn a_todo_closed_as_done_is_not_waited_for() {
    let mut w = with(vec![step("一", "", &[], StepMark::Open)]);
    assert!(!met(&w, &on("task", "一")));
    (w.task_outcomes).insert("task".into(), Outcome::Abandoned);
    assert!(!met(&w, &on("task", "一")), "given up is not done");
    (w.task_outcomes).insert("task".into(), Outcome::Completed);
    assert!(met(&w, &on("task", "一")));
    assert!(flows(&w, now()).is_empty(), "closed todos are off the page");
}

#[test]
fn a_todo_stands_where_its_steps_do() {
    let state = |steps| {
        let mut w = with(steps);
        for s in &mut w.agent_sessions {
            s.task = None;
        }
        status::task_state(&w, &w.tasks[0], now())
    };
    use StepMark::Open;
    let planned = step("一", "", &[], Open);
    assert_eq!(state(vec![planned.clone()]), TaskState::NotStarted);
    let half = vec![step("零", "", &[], done("好")), planned];
    assert_eq!(state(half), TaskState::Noted);
    let running = vec![step("一", "running", &[], Open)];
    assert_eq!(state(running), TaskState::Working);
    let all = vec![step("一", "running", &[], done("好"))];
    assert_eq!(state(all), TaskState::Claimed, "only the user closes it");
}

#[test]
fn todos_that_need_the_user_come_first_and_finished_ones_last() {
    use StepMark::Open;
    let mut w = with(vec![step("一", "review", &[], done("好"))]);
    for (id, by) in [("b", "running"), ("c", "waiting")] {
        let mut task = w.tasks[0].clone();
        task.id = id.into();
        w.tasks.push(task);
        (w.task_steps.as_mut().unwrap()).insert(id.into(), vec![step("一", by, &[], Open)]);
    }
    let order: Vec<_> = (flows(&w, now()).iter())
        .map(|f| f.task.id.clone())
        .collect();
    assert_eq!(order, ["c", "b", "task"]);
}
