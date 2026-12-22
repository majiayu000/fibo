//! Opens a due todo as 开始 does from the phone: a new tab in the todo's space, its Agent
//! handed the todo and its progress, the conversation counted as working for it.
use super::*;
use crate::agents::launch::launch;
use fibo_core::model::AgentStart;

pub(super) fn start(
    shared: &Shared,
    task: &str,
    with: &TaskStart,
    terminal: String,
) -> io::Result<()> {
    let request = request(&lock(shared)?.workspace, task, with, terminal)?;
    client::launch::dispatch(shared, request).map(|_| ())
}

pub(super) fn request(
    w: &Workspace,
    task: &str,
    with: &TaskStart,
    terminal: String,
) -> io::Result<Request> {
    let (agent, cwd) = (with.agent, with.cwd.clone());
    if agent.spec().is_none() {
        // A declared Agent whose file is gone.
        return Err(io::Error::other("its agent is not known here any more"));
    }
    let task = (w.tasks.iter().find(|t| t.id == task))
        .ok_or_else(|| io::Error::other(t!("这个待办不在了")))?;
    let space = task.space.clone();
    let runtime = fibo_core::plugin_context::runtime().unwrap_or_default();
    let socket = runtime.join("workbench.sock");
    let colors = fibo_core::scheme::LaunchColors::for_socket(&socket, &space);
    let handoff = w.task_handoff(task, "fibo todo note");
    let shell = fibo_platform::shell::interactive();
    let label = agent.key().to_lowercase();
    let (argv, first) = launch(&shell, &label, agent.command(), Some(&handoff), &[], false)?;
    Ok(Request::LaunchTab {
        launch: Box::new(Request::Launch {
            id: terminal.clone(),
            space: space.clone(),
            argv,
            cwd,
            cols: 100,
            rows: 30,
            scheme: colors.base(),
            colors: Some(colors),
            start: Some(AgentStart::new(agent, first)),
        }),
        task_to_start: Some(task.id.clone()),
        tab: fibo_core::model::Tab {
            id: format!("tab-{terminal}"),
            space,
            default_task: Some(task.id.clone()),
            title: String::new(),
            layout: Some(fibo_core::layout::Layout::Leaf(terminal)),
        },
    })
}
