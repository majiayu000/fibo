//! `fibo step`: what the conversation handing out work writes down about a todo, so the
//! window can draw it: its steps, who has each, which wait for which, what came of them.
//! Nothing here starts, prompts or closes anything.
use super::list_text::{one_line, pad, paint};
use super::todo::{deliver_edit, own_session, pick, print_json, space_name, todo_named};
use super::*;
use fibo_core::model::short_id;
use fibo_core::task_flow::{flow, flows, met, Flow, FlowStep, StepState};
use fibo_core::time;

/// The command's lines in the usage text.
pub(super) const USAGE: &str = tk!("\
fibo step list [--task <待办>] [--json]      每件事分成哪几步、谁在做、卡在哪；不写 --task 就是全部
fibo step set <步骤> [--task <待办>] [--session <会话>|none] [--after <步骤,步骤>|none]
              [--wait <等谁做什么> | --ask <要用户定什么> [--way <选项>]… | --done <结果> [--left <没做到的>] | --open] [--json]
                                           加一步，或改已有的一步；只改写了的那几项。--session 写终端编号、会话编号、
                                             会话名或 me（自己）；--after 写它要等哪几步，别的待办里的写成 <待办>/<步骤>；
                                             --way 给 --ask 配一个能直接点的回答，一个选项写一次，最多四个；
                                             --open 去掉 --wait、--ask、--done。只记下来，不会启动或催任何会话
fibo step remove <步骤> [--task <待办>]      去掉一步，等它的步骤不再等它");

pub(super) fn step(a: Args) -> io::Result<()> {
    match a.arg(0, t!("子命令（list、set、remove）"))? {
        "list" => list(a),
        "set" => set(a),
        "remove" => remove(a),
        other => Err(io::Error::other(t!(
            "没有 fibo step {other}\n用法：\n{usage}",
            other,
            usage = a.usage()
        ))),
    }
}

/// The workspace of a host that keeps steps.
fn stepped(a: &Args) -> io::Result<Workspace> {
    let w = workspace(&a.socket)?;
    if w.task_steps.is_none() {
        return Err(io::Error::other(t!(
            "后台还是旧版，不会记步骤；重启 Fibo 后再用"
        )));
    }
    Ok(w)
}

/// `--session`: a terminal or a conversation, by whatever the caller has at hand.
fn named_session(w: &Workspace, needle: &str) -> io::Result<String> {
    let needle = needle.trim();
    if needle.is_empty() {
        return Err(io::Error::other(t!(
            "--{name} 需要一个值",
            name = "session"
        )));
    }
    if needle == "me" {
        return own_session(w).ok_or_else(|| io::Error::other(t!("这个终端里没有会话")));
    }
    let mut found: Vec<&AgentSession> = (w.agent_sessions.iter())
        .map(|s| &**s)
        .filter(|s| s.id.starts_with(needle) || s.cli_session_id.starts_with(needle))
        .collect();
    if found.is_empty() {
        found = (w.agent_sessions.iter())
            .map(|s| &**s)
            .filter(|s| w.session_title(s) == needle)
            .collect();
    }
    match found.as_slice() {
        [one] => Ok(one.id.clone()),
        [] => {
            let terminal = resolve(w, needle).map_err(|_| {
                io::Error::other(t!(
                    "没有会话或终端对得上「{needle}」；fibo list 能看编号和会话名",
                    needle
                ))
            })?;
            w.current_agent(&terminal)
                .map(|s| s.id.clone())
                .ok_or_else(|| io::Error::other(t!("终端 {needle} 里没有 Agent 会话", needle)))
        }
        many => {
            let ids: Vec<&str> = many.iter().map(|s| s.id.as_str()).collect();
            Err(io::Error::other(t!(
                "「{needle}」对得上 {n} 个会话，请写编号：{ids}",
                needle,
                n = many.len(),
                ids = ids.join(t!("、"))
            )))
        }
    }
}

/// `--after`: names in the same todo, or `<待办>/<步骤>`.
fn named_steps(w: &Workspace, task: &str, names: &str) -> io::Result<Vec<StepRef>> {
    if names.trim().eq_ignore_ascii_case("none") {
        return Ok(vec![]);
    }
    (names.split([',', '，']))
        .map(|name| {
            let (task, step) = match name.rsplit_once('/') {
                Some((todo, step)) => (todo_named(w, todo.trim())?.id.as_str(), step),
                None => (task, name),
            };
            Ok(StepRef {
                task: task.into(),
                step: step.trim().into(),
            })
        })
        .collect()
}

/// The one of `--wait`, `--ask`, `--done` and `--open` that was given.
fn mark(a: &Args) -> io::Result<Option<StepMark>> {
    let mut marks = vec![];
    if let Some(text) = a.value("wait") {
        marks.push(StepMark::Waits(text.into()));
    }
    if let Some(text) = a.value("ask") {
        marks.push(StepMark::Asks(text.into()));
    }
    if let Some(said) = a.value("done") {
        marks.push(StepMark::Done {
            said: said.into(),
            left: a.value("left").map(str::to_owned),
        });
    } else if a.has("left") {
        return Err(io::Error::other(t!("--left 要和 --done 一起写")));
    }
    if a.has("open") {
        marks.push(StepMark::Open);
    }
    if marks.len() > 1 {
        return Err(io::Error::other(t!(
            "--wait、--ask、--done、--open 一次只能写一个"
        )));
    }
    Ok(marks.pop())
}

fn set(a: Args) -> io::Result<()> {
    let before = stepped(&a)?;
    let task = pick(&before, &a)?.id.clone();
    let name = a.arg(1, t!("步骤名"))?.trim().to_owned();
    if a.has_arg(2) {
        return Err(io::Error::other(t!("步骤名里有空格时要加引号")));
    }
    let mut changes = vec![];
    if let Some(who) = a.value("session") {
        let none = who.trim().eq_ignore_ascii_case("none");
        let session = (!none).then(|| named_session(&before, who)).transpose()?;
        changes.push(StepChange::By(session));
    }
    if let Some(after) = a.value("after") {
        changes.push(StepChange::After(named_steps(&before, &task, after)?));
    }
    changes.extend(mark(&a)?.map(StepChange::Mark));
    let edit = Edit::SetTaskStep {
        task: task.clone(),
        step: name.clone(),
        from: own_session(&before),
        changes,
        ways: a.values("way"),
    };
    let w = match deliver_edit(&a, edit)? {
        Reply::Workspace(w) => w,
        _ => workspace(&a.socket)?,
    };
    let now = time::now();
    let here = StepRef { task, step: name };
    let Some(todo) = w.tasks.iter().find(|t| t.id == here.task) else {
        return Ok(());
    };
    let Some(flow) = flow(&w, todo, now) else {
        return Ok(());
    };
    if a.has("json") {
        return print_json(&flow_json(&w, &flow));
    }
    for step in flow.steps.iter().filter(|s| s.at.name == here.step) {
        println!("{}  {}", step.at.name, status_line(&w, step));
    }
    if !a.has("done") {
        return Ok(());
    }
    for (todo, step) in freed(&before, &w, &here, now) {
        let who = step.who(&w).unwrap_or_else(|| step.state.label().into());
        println!(
            "{}",
            t!(
                "轮到「{step}」了（{todo} · {who}）",
                step = &step.at.name,
                todo = &todo.title,
                who
            )
        );
    }
    Ok(())
}

/// Only a new completion releases followers. Correcting the evidence does not.
fn freed<'a>(
    before: &Workspace,
    w: &'a Workspace,
    on: &StepRef,
    now: u64,
) -> Vec<(&'a Task, FlowStep<'a>)> {
    if met(before, on) || !met(w, on) {
        return vec![];
    }
    (flows(w, now).into_iter())
        .flat_map(|flow| {
            let task = flow.task;
            flow.steps.into_iter().map(move |step| (task, step))
        })
        .filter(|(_, step)| {
            step.at.after.contains(on)
                && !matches!(
                    step.state,
                    StepState::Behind | StepState::Done | StepState::Waits
                )
                && !step.state.needs_you()
        })
        .collect()
}

fn remove(a: Args) -> io::Result<()> {
    let w = stepped(&a)?;
    let task = pick(&w, &a)?.id.clone();
    let step = a.arg(1, t!("步骤名"))?.trim().to_owned();
    deliver_edit(&a, Edit::RemoveTaskStep { task, step }).map(|_| ())
}

fn list(a: Args) -> io::Result<()> {
    let w = stepped(&a)?;
    let now = time::now();
    let shown: Vec<Flow> = match a.value("task") {
        Some(_) => flow(&w, pick(&w, &a)?, now).into_iter().collect(),
        None => flows(&w, now),
    };
    if a.has("json") {
        let rows = shown.iter().map(|f| flow_json(&w, f)).collect();
        return print_json(&serde_json::Value::Array(rows));
    }
    if shown.is_empty() {
        println!("{}", t!("还没有分成步骤的待办"));
        return Ok(());
    }
    let color = {
        use std::io::IsTerminal;
        io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
    };
    print!("{}", render(&w, &shown, color));
    Ok(())
}

/// Its state, then what is known beyond it.
fn status_line(w: &Workspace, step: &FlowStep) -> String {
    let label = step.state.label();
    let more = match (step.state, &step.at.mark) {
        (StepState::Behind, _) => (step.at.after.iter())
            .filter(|on| !met(w, on))
            .map(|on| on.step.as_str())
            .collect::<Vec<_>>()
            .join(t!("、")),
        (_, StepMark::Asks(text)) => text.clone(),
        (_, StepMark::Done { said, left }) => match left {
            Some(left) => t!("{said}（没做到：{left}）", said, left),
            None => said.clone(),
        },
        _ => step.line(w),
    };
    if more.is_empty() || more == label {
        return label.into();
    }
    t!("{label}：{more}", label, more = one_line(&more))
}

fn tone(state: StepState) -> &'static str {
    match state {
        s if s.needs_you() => "38;5;208",
        StepState::Session(Status::Running) => "38;5;221",
        StepState::Session(Status::Review) => "38;5;79",
        StepState::Behind | StepState::Done => "2",
        _ => "",
    }
}

fn render(w: &Workspace, flows: &[Flow], color: bool) -> String {
    let mut out = String::new();
    for flow in flows {
        let head = t!(
            "{id}  {title}  {space} · {n} 步做好 {done} 步",
            id = short_id(w, &flow.task.id),
            title = one_line(&flow.task.title),
            space = space_name(w, &flow.task.space),
            n = flow.steps.len(),
            done = flow.done()
        );
        out.push_str(&head);
        out.push('\n');
        let wide = (flow.steps.iter())
            .map(|s| fibo_core::reason::width(&s.at.name))
            .max()
            .unwrap_or(0);
        for step in &flow.steps {
            let who = match step.who(w) {
                Some(who) => t!("  〔{who}〕", who = one_line(&who)),
                None => String::new(),
            };
            out.push_str(&format!(
                "  {}  {}{}\n",
                pad(&step.at.name, wide),
                paint(color, tone(step.state), &status_line(w, step)),
                paint(color, "2", &who),
            ));
        }
    }
    out
}

fn flow_json(w: &Workspace, flow: &Flow) -> serde_json::Value {
    let steps: Vec<_> = (flow.steps.iter())
        .map(|s| {
            let (said, left) = match &s.at.mark {
                StepMark::Done { said, left } => (Some(said), left.as_ref()),
                StepMark::Waits(text) | StepMark::Asks(text) => (Some(text), None),
                StepMark::Open => (None, None),
            };
            serde_json::json!({
                "name": s.at.name,
                "state": s.state.key(),
                "state_label": s.state.label(),
                "said": said,
                "left": left,
                "ways": s.at.ways,
                "session": s.at.by.as_ref().map(|by| serde_json::json!({
                    "id": by.id,
                    "agent": by.agent.key(),
                    "title": s.who(w),
                    "terminal": s.session.and_then(|s| s.terminal.as_ref()),
                })),
                "after": s.at.after.iter().map(|on| serde_json::json!({
                    "task": on.task,
                    "step": on.step,
                    "done": met(w, on),
                })).collect::<Vec<_>>(),
                "at": s.at.at,
            })
        })
        .collect();
    serde_json::json!({
        "id": flow.task.id,
        "title": flow.task.title,
        "space": space_name(w, &flow.task.space),
        "done": flow.done(),
        "steps": steps,
    })
}

#[cfg(test)]
#[path = "step_tests.rs"]
mod tests;
