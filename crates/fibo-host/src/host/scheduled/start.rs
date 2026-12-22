//! Opens a due todo as 开始 does from the phone: a new tab in the todo's space, its Agent
//! handed the todo and its progress, the conversation counted as working for it.
use super::*;
use client::launch::{dispatch, AgentTab};

pub(super) fn start(
    shared: &Shared,
    task: &str,
    with: &TaskStart,
    terminal: String,
) -> io::Result<()> {
    let request = request(&lock(shared)?.workspace, task, with, terminal)?;
    dispatch(shared, request).map(|_| ())
}

pub(super) fn request(
    w: &Workspace,
    task: &str,
    with: &TaskStart,
    terminal: String,
) -> io::Result<Request> {
    let task = (w.tasks.iter().find(|t| t.id == task))
        .ok_or_else(|| io::Error::other(t!("这个待办不在了")))?;
    AgentTab {
        agent: with.agent,
        text: &w.task_handoff(task, "fibo todo note"),
        space: task.space.clone(),
        cwd: with.cwd.clone(),
        task: Some(task.id.clone()),
        only_one: true,
        terminal,
    }
    .request()
}
