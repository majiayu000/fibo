//! `Request::StartManager`: 总管 starts in a space of its own, on the folder with its rules
//! (`crate::manager`), as one terminal that ends with its Agent.
use super::*;
use fibo_core::layout::Layout;
use fibo_core::not_ui;

/// Two windows starting it at once would each leave one running.
static STARTING: Mutex<()> = Mutex::new(());

/// `agent`: a new conversation with that one, in place of the one there is. Without it, the
/// last conversation goes on; one that runs already is left as it is.
pub(super) fn start(shared: &Shared, agent: Option<Agent>, terminal: String) -> io::Result<Reply> {
    let _one = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    let (root, replaced) = {
        let host = lock(shared)?;
        let w = &host.workspace;
        let resent = w.terminals.iter().any(|t| t.id == terminal);
        if resent || (agent.is_none() && matches!(w.manager(), Manager::Up { .. })) {
            return Ok(Reply::Workspace(host.snapshot()));
        }
        let tabs: Vec<String> = (w.tabs.iter())
            .filter(|t| t.space == MANAGER_SPACE)
            .map(|t| t.id.clone())
            .collect();
        (host.store.folder()?, tabs)
    };
    let folder = crate::manager::write_folder(&root)?;
    let request = {
        let mut host = lock(shared)?;
        let folder = folder.to_string_lossy().into_owned();
        if host.workspace.manager_folder() != Some(folder.as_str()) {
            let mut next = host.workspace.clone();
            next.spaces.retain(|s| s.id != MANAGER_SPACE);
            next.spaces.push(Space {
                id: MANAGER_SPACE.into(),
                name: t!("总管").into(),
                cwd: folder.clone(),
            });
            host.commit(next)?;
        }
        launch(&host.workspace, agent, terminal, folder)?
    };
    // The new one first: when it cannot start, the one there was is still there.
    client::launch::dispatch(shared, request)?;
    for id in replaced {
        client::edit::edit(shared, Edit::CloseTab { id, expect: None }, None)?;
    }
    Ok(Reply::Workspace(lock(shared)?.snapshot()))
}

fn launch(
    w: &Workspace,
    agent: Option<Agent>,
    terminal: String,
    folder: String,
) -> io::Result<Request> {
    let (command, start) = match (agent, w.manager()) {
        (Some(agent), _) => {
            if agent.spec().is_none() {
                return Err(io::Error::other(t!("这个 Agent 已经不在了，没有启动")));
            }
            (agent.command(), AgentStart::new(agent, None))
        }
        (None, Manager::Down { last: Some(s), .. }) => {
            (w.resume_command(s), w.resume_start(s, false))
        }
        (None, _) => return Err(io::Error::other(t!("总管还没有对话可以接着，先开始一个"))),
    };
    let shell = fibo_platform::shell::interactive();
    let runtime = fibo_core::plugin_context::runtime().unwrap_or_default();
    let colors = fibo_core::scheme::LaunchColors::for_socket(
        &runtime.join(not_ui!("workbench.sock")),
        MANAGER_SPACE,
    );
    Ok(Request::LaunchTab {
        launch: Box::new(Request::Launch {
            id: terminal.clone(),
            space: MANAGER_SPACE.into(),
            argv: fibo_platform::shell::run(&shell, &command),
            cwd: folder,
            cols: 100,
            rows: 30,
            scheme: colors.base(),
            colors: Some(colors),
            start: Some(start),
        }),
        task_to_start: None,
        tab: Tab {
            id: format!("tab-{terminal}"),
            space: MANAGER_SPACE.into(),
            default_task: None,
            title: String::new(),
            layout: Some(Layout::Leaf(terminal)),
        },
    })
}

#[cfg(test)]
#[path = "manager_tests.rs"]
mod tests;
