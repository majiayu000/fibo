//! `fibo todo`: what an Agent writes down and writes back. There is no way to mark one
//! done here on purpose: completing a todo is the user's call, made in the window.
use super::*;
use fibo_core::model::{days_until, due_label, parse_due, short_id};
use fibo_core::status::task_state;
use fibo_core::time;

pub(super) fn todo(a: Args) -> io::Result<()> {
    match a.arg(0, t!("子命令（list、show、add、note）"))? {
        "list" => list(a),
        "show" => show(a),
        "add" => add(a),
        "note" => note(a),
        "done" | "complete" | "close" => Err(io::Error::other(t!(
            "待办只由用户在窗口里标记完成，Agent 不能标；把结果写成 fibo todo note，等用户看"
        ))),
        other => Err(io::Error::other(t!(
            "没有 fibo todo {other}\n用法：\n{usage}",
            other,
            usage = a.usage()
        ))),
    }
}

/// The conversation whose CLI says it ran this command. Its terminal's variable may be
/// missing or another terminal's when the command comes from a shared daemon.
fn calling_session(w: &Workspace) -> Option<&AgentSession> {
    session_named(w, &fibo_host::calling_conversations())
}
fn session_named<'a>(w: &'a Workspace, ids: &[(Agent, String)]) -> Option<&'a AgentSession> {
    w.agent_sessions
        .iter()
        .find(|s| {
            ids.iter()
                .any(|(a, id)| *a == s.runtime && *id == s.cli_session_id)
        })
        .map(|s| &**s)
}
pub(super) fn own_terminal(w: &Workspace) -> Option<String> {
    // A conversation not tied to a pane yet still runs in the one its variable names,
    // unless a background daemon runs it (`terminal_env`).
    calling_session(w)
        .and_then(|session| session.terminal.clone())
        .or_else(fibo_host::terminal_env)
}
/// The conversation running the caller, if there is one.
pub(super) fn own_session(w: &Workspace) -> Option<String> {
    if let Some(session) = calling_session(w) {
        return Some(session.id.clone());
    }
    w.current_agent(&own_terminal(w)?).map(|s| s.id.clone())
}
/// `--task`: a todo's id, the start of it, or its exact title. Without it, the todo the
/// calling terminal works for.
pub(super) fn pick<'a>(w: &'a Workspace, a: &Args) -> io::Result<&'a Task> {
    let Some(needle) = a.value("task") else {
        return own_terminal(w)
            .and_then(|term| w.terminal_task(&term))
            .ok_or_else(|| {
                io::Error::other(t!(
                    "这个终端没有关联待办：用 --task <待办> 指定，fibo todo list 能看编号"
                ))
            });
    };
    todo_named(w, needle)
}
pub(super) fn todo_named<'a>(w: &'a Workspace, needle: &str) -> io::Result<&'a Task> {
    // A blank --task is not an omitted flag or a prefix for the only todo.
    if needle.trim().is_empty() {
        return Err(io::Error::other(t!("--{name} 需要一个值", name = "task")));
    }
    let found: Vec<&Task> = w
        .tasks
        .iter()
        .filter(|task| task.id.starts_with(needle) || task.title == needle)
        .collect();
    match found.as_slice() {
        [task] => Ok(task),
        [] => Err(io::Error::other(t!("没有这个待办：{needle}", needle))),
        many => Err(io::Error::other(t!(
            "有 {n} 个待办对得上「{needle}」，多写几位编号",
            n = many.len(),
            needle
        ))),
    }
}
pub(super) fn space_name<'a>(w: &'a Workspace, id: &'a str) -> &'a str {
    w.spaces
        .iter()
        .find(|s| s.id == id)
        .map_or(id, |s| s.name.as_str())
}
/// The space whose folder holds `cwd`, the deepest when they nest.
fn space_at<'a>(w: &'a Workspace, cwd: &Path) -> Option<&'a Space> {
    w.shown_spaces()
        .filter(|s| !s.cwd.is_empty() && cwd.starts_with(&s.cwd))
        .max_by_key(|s| s.cwd.len())
}
/// The space `--space` names: its whole id, else its name when no other has it.
pub(super) fn space_named(w: &Workspace, needle: &str) -> io::Result<String> {
    let not_found = || io::Error::other(t!("没有这个空间：{needle}", needle));
    if needle.trim().is_empty() {
        return Err(not_found());
    }
    // A display name can also be another space's ID.
    if w.shown_spaces().any(|s| s.id == needle) {
        return Ok(needle.to_owned());
    }
    let ids: Vec<&str> = (w.shown_spaces())
        .filter(|s| s.name == needle)
        .map(|s| s.id.as_str())
        .collect();
    match ids.as_slice() {
        [] => Err(not_found()),
        [id] => Ok((*id).to_owned()),
        many => Err(io::Error::other(t!(
            "空间「{needle}」重名，请用 --space 指定一个编号：{ids}",
            needle,
            ids = many.join(t!("、"))
        ))),
    }
}
pub(super) fn space_names(w: &Workspace) -> String {
    let names: Vec<&str> = w.shown_spaces().map(|s| s.name.as_str()).collect();
    names.join(t!("、"))
}
/// `--space`, else the calling terminal's space, else the one this folder is in, else the
/// only space there is. 总管 has to say: what it notes belongs to somebody else's space.
fn pick_space(w: &Workspace, a: &Args) -> io::Result<String> {
    if let Some(needle) = a.value("space") {
        return space_named(w, needle);
    }
    if let Some(tab) = own_terminal(w)
        .and_then(|term| w.terminal_tab(&term).cloned())
        .filter(|tab| tab.space != MANAGER_SPACE)
    {
        return Ok(tab.space);
    }
    let here = std::env::current_dir().ok();
    if let Some(space) = here.and_then(|cwd| space_at(w, &cwd)) {
        return Ok(space.id.clone());
    }
    let mut spaces = w.shown_spaces();
    match (spaces.next(), spaces.next()) {
        (Some(only), None) => Ok(only.id.clone()),
        _ => Err(io::Error::other(t!(
            "用 --space <空间> 说记到哪：{spaces}",
            spaces = space_names(w)
        ))),
    }
}
/// `--due`: None when not given, Some(None) for `none`. Checked before anything is sent.
fn due_flag(a: &Args) -> io::Result<Option<Option<String>>> {
    a.value("due")
        .map(|v| parse_due(v, time::now()).map_err(io::Error::other))
        .transpose()
}
pub(super) fn deliver_edit(a: &Args, edit: Edit) -> io::Result<Reply> {
    let request = Request::Edit {
        request: Some(RequestId::fresh()),
        edit,
    };
    deliver(&a.socket, &request, PATIENCE).into_result()
}
pub(super) fn print_json(value: &serde_json::Value) -> io::Result<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(value).map_err(io::Error::other)?
    );
    Ok(())
}

fn task_json(w: &Workspace, task: &Task, now: u64) -> serde_json::Value {
    let state = task_state(w, task, now);
    let log = w.task_logs.get(&task.id).cloned().unwrap_or_default();
    serde_json::json!({
        "id": task.id,
        "title": task.title,
        "said": task.description,
        "acceptance": task.acceptance.iter().map(|c| &c.description).collect::<Vec<_>>(),
        "space": space_name(w, &task.space),
        "state": state.label(),
        "closed": state.closed(),
        "created": log.created,
        "closed_at": log.closed,
        "due": log.due,
        "due_in": log.due.as_deref().and_then(|d| days_until(d, now)),
        "source": log.source,
        "notes": log.notes,
    })
}

fn list(a: Args) -> io::Result<()> {
    let w = workspace(&a.socket)?;
    let now = time::now();
    let shown: Vec<&Task> = w
        .tasks
        .iter()
        .filter(|task| a.has("all") || !task_state(&w, task, now).closed())
        .collect();
    if a.has("json") {
        let rows: Vec<_> = shown.iter().map(|task| task_json(&w, task, now)).collect();
        return print_json(&serde_json::Value::Array(rows));
    }
    if shown.is_empty() {
        println!("{}", t!("没有待办"));
        return Ok(());
    }
    let lines = shown
        .into_iter()
        .map(|task| super::todo_text::Line {
            id: short_id(&w, &task.id).to_owned(),
            state: task_state(&w, task, now),
            space: space_name(&w, &task.space).to_owned(),
            title: task.title.clone(),
            due: w
                .task_due(&task.id)
                .map(|d| (due_label(d, now), days_until(d, now))),
            note: w
                .task_logs
                .get(&task.id)
                .and_then(|log| log.notes.last())
                .map_or(String::new(), |n| n.text.clone()),
        })
        .collect();
    let color = {
        use std::io::IsTerminal;
        io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
    };
    print!("{}", super::todo_text::render(lines, color));
    Ok(())
}

fn show(a: Args) -> io::Result<()> {
    let w = workspace(&a.socket)?;
    let now = time::now();
    let task = pick(&w, &a)?;
    if a.has("json") {
        return print_json(&task_json(&w, task, now));
    }
    println!(
        "{}  {}  {}\n{}",
        short_id(&w, &task.id),
        task_state(&w, task, now).label(),
        space_name(&w, &task.space),
        task.title
    );
    if let Some(due) = w.task_due(&task.id) {
        println!("{due}  {}", due_label(due, now));
    }
    if !task.description.trim().is_empty() {
        println!("\n{}\n{}", t!("用户写的："), task.description.trim());
    }
    if !task.acceptance.is_empty() {
        println!("\n{}", t!("验收标准："));
        for c in &task.acceptance {
            println!("- {}", c.description);
        }
    }
    if let Some(log) = w.task_logs.get(&task.id).filter(|l| !l.notes.is_empty()) {
        println!("\n{}", t!("进展："));
        for n in &log.notes {
            println!("- {} {}", time::ago(n.at, now), n.text);
        }
    }
    Ok(())
}

fn add(a: Args) -> io::Result<()> {
    let w = workspace(&a.socket)?;
    let title = a.text(1)?;
    let due = due_flag(&a)?.flatten();
    let space = pick_space(&w, &a)?;
    let session = own_session(&w);
    // Resolve --work before writing: on error the caller gets no id and may retry.
    let worker = match (a.has("work"), &session) {
        (false, _) => None,
        (true, Some(id)) => Some(id.clone()),
        (true, None) => {
            return Err(io::Error::other(t!(
                "这个终端里没有会话，--work 没有东西可关联"
            )));
        }
    };
    let task = Task {
        id: uuid::Uuid::new_v4().to_string(),
        space,
        title: title.trim().to_owned(),
        description: a.value("said").unwrap_or_default().trim().to_owned(),
        acceptance: (a.value("done-when").map(str::trim))
            .filter(|c| !c.is_empty())
            .map(|c| AcceptanceCriterion {
                id: uuid::Uuid::new_v4().to_string(),
                description: c.to_owned(),
                evidence: vec![],
            })
            .into_iter()
            .collect(),
        agent: w.settings.default_agent,
    };
    let id = task.id.clone();
    // A later failed read must not turn a confirmed add into a failed command.
    let shown = match deliver_edit(&a, Edit::AddTaskFrom { task, session })? {
        Reply::Workspace(w) => short_id(&w, &id),
        _ => &id,
    };
    // Only when asked: most things noted mid-conversation are not what it is working on.
    if let Some(session) = worker {
        deliver_edit(
            &a,
            Edit::AssignTask {
                id: session,
                task: Some(id.clone()),
            },
        )
        .map_err(|e| {
            io::Error::new(
                e.kind(),
                t!(
                    "待办已记下（{id}），--work 未能确认会话关联。请核对该待办，避免重复添加\n{e}",
                    id,
                    e
                ),
            )
        })?;
    }
    // Last: a host too old for it has written the rest by then, and says so.
    if let Some(due) = due {
        let set = Edit::SetTaskDue {
            task: id.clone(),
            due: Some(due),
        };
        if let Err(e) = deliver_edit(&a, set) {
            return Err(io::Error::other(t!(
                "待办已记下（{id}），到期日没设上：{e}\n后台可能还是旧版；重启 Fibo 后用 fibo todo note --task {id} --due <日期> 补上",
                id = &id,
                e
            )));
        }
    }
    if a.has("json") {
        return print_json(&serde_json::json!({ "id": id }));
    }
    println!("{shown}");
    Ok(())
}

/// Who wrote a note: the caller's conversation if it works for this todo or noted it, else
/// the one conversation working for it. A daemon may carry another terminal's variable, so
/// an unrelated conversation is never named.
fn note_session(w: &Workspace, task: &str) -> Option<String> {
    let own = own_session(w).filter(|id| {
        let works = w
            .agent_sessions
            .iter()
            .any(|s| &s.id == id && s.task.as_deref() == Some(task));
        works || w.task_logs.get(task).and_then(|l| l.source.as_ref()) == Some(id)
    });
    own.or_else(|| {
        let mut working = w
            .agent_sessions
            .iter()
            .filter(|s| s.current && s.task.as_deref() == Some(task));
        match (working.next(), working.next()) {
            (Some(only), None) => Some(only.id.clone()),
            _ => None,
        }
    })
}

fn note(a: Args) -> io::Result<()> {
    let w = workspace(&a.socket)?;
    let due = due_flag(&a)?;
    // Only moving the day writes no note: a note is progress, and any note turns
    // 未开始 into 有进展. A claim of done still needs its evidence.
    let text = match (a.has_arg(1), &due) {
        (false, Some(_)) if !a.has("done") => None,
        _ => Some(a.text(1)?),
    };
    let task = pick(&w, &a)?.id.clone();
    let session = note_session(&w, &task);
    // The day first: a host too old for it refuses before the note is written, so a
    // retry after restarting writes the note once.
    if let Some(due) = due {
        deliver_edit(
            &a,
            Edit::SetTaskDue {
                task: task.clone(),
                due,
            },
        )?;
    }
    let Some(text) = text else {
        return Ok(());
    };
    deliver_edit(
        &a,
        Edit::AddTaskNote {
            task,
            session,
            text,
            done: a.has("done"),
        },
    )
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A CLI names a conversation by its own id, which is not the workbench's.
    #[test]
    fn a_cli_names_a_conversation_by_its_own_id() {
        let mut w = fibo_core::sample::every_state();
        let target = &mut w.agent_sessions[0];
        target.id = "workbench-id".into();
        target.cli_session_id = "cli-id".into();
        let runtime = target.runtime;
        let other = Agent::all().into_iter().find(|a| *a != runtime).unwrap();

        let named =
            |agent, id: &str| session_named(&w, &[(agent, id.to_owned())]).map(|s| s.id.as_str());
        assert_eq!(named(runtime, "cli-id"), Some("workbench-id"));
        assert_eq!(named(runtime, "workbench-id"), None);
        assert_eq!(named(other, "cli-id"), None, "another CLI's id space");
    }
}
