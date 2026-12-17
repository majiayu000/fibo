//! The line a conversation starting in a Fibo terminal is told about todos due today or
//! earlier, after `fibo --skill session`. A date in a title never comes back on its own;
//! this is where one does, in a place every conversation already reads.
use super::*;
use fibo_core::model::{due_label, short_id};
use fibo_core::time;

/// At most this many are named; the rest are counted. Every conversation pays for it.
const SHOWN: usize = 3;
/// The CLI waits on the session-start hook; a slow or missing host must not hold it.
const WAIT: Duration = Duration::from_millis(1500);

/// The reminder for the host the caller's terminal belongs to, or nothing: no host, no
/// todos due, or any error. It never fails a session start.
pub(crate) fn session_reminder() -> String {
    let Some(runtime) = std::env::var_os("MOORING_RUNTIME")
        .map(PathBuf::from)
        .or_else(|| app_runtime().ok())
    else {
        return String::new();
    };
    let socket = runtime.join("workbench.sock");
    let request = Request::Workspace;
    match fibo_core::delivery::attempt_with_timeout(&socket, &request, WAIT).into_result() {
        Ok(Reply::Workspace(w)) => reminder(&w, time::now()),
        _ => String::new(),
    }
}

pub(super) fn reminder(w: &Workspace, now: u64) -> String {
    let due = w.due_tasks(now);
    if due.is_empty() {
        return String::new();
    }
    let mut out = t!(
        "今天到期或已过期的 Fibo 待办 {n} 条：在合适的时候提醒用户一句，别丢下手头的事去做。",
        n = due.len()
    );
    out.push('\n');
    for (task, _) in due.iter().take(SHOWN) {
        let space = (w.spaces.iter())
            .find(|s| s.id == task.space)
            .map_or(task.space.as_str(), |s| s.name.as_str());
        let label = w.task_due(&task.id).map(|d| due_label(d, now));
        out.push_str(&format!(
            "- {} · {space} · {} ({})\n",
            label.unwrap_or_default(),
            fibo_core::reason::fit(&task.title.replace('\n', " "), 60),
            short_id(w, &task.id),
        ));
    }
    if due.len() > SHOWN {
        out.push_str(&t!(
            "- 还有 {n} 条，fibo todo list 能看全",
            n = due.len() - SHOWN
        ));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn todo(w: &mut Workspace, id: &str, due: &str) {
        let space = w.spaces[0].id.clone();
        w.edit(Edit::AddTask(Task {
            id: id.into(),
            space,
            title: format!("复看 {id}"),
            description: String::new(),
            acceptance: vec![],
            agent: Agent::Claude,
        }))
        .unwrap();
        w.edit(Edit::SetTaskDue {
            task: id.into(),
            due: Some(due.into()),
        })
        .unwrap();
    }

    #[test]
    fn nothing_due_says_nothing() {
        let mut w = fibo_core::sample::every_state();
        let now = time::now();
        assert_eq!(reminder(&w, now), "");
        todo(&mut w, "far-future-todo", "2999-01-01");
        assert_eq!(reminder(&w, now), "", "not due yet");
    }

    #[test]
    fn due_todos_are_named_up_to_three_and_the_rest_counted() {
        let mut w = fibo_core::sample::every_state();
        for (i, day) in ["2001-01-05", "2001-01-01", "2001-01-03", "2001-01-02"]
            .iter()
            .enumerate()
        {
            todo(&mut w, &format!("due-todo-{i}"), day);
        }
        let out = reminder(&w, time::now());
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 5, "{out}");
        assert!(lines[0].contains("4 条"), "{out}");
        assert!(
            lines[1].contains("复看 due-todo-1"),
            "longest overdue first: {out}"
        );
        assert!(lines[1].contains("已到期"), "{out}");
        assert!(lines[4].contains("还有 1 条"), "{out}");
    }
}
