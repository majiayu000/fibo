//! `Request::StartManager`: 总管 starts in a space of its own, on the folder with its rules
//! (`crate::manager`), as one terminal that ends with its Agent.
use super::*;
use fibo_core::layout::Layout;
use fibo_core::not_ui;

/// Two windows starting it at once would each leave one running.
static STARTING: Mutex<()> = Mutex::new(());

/// Choosing an Agent for the first time does not authorize ending another window's chat.
pub(super) fn start(
    shared: &Shared,
    agent: Option<Agent>,
    terminal: String,
    replace_terminal: Option<String>,
) -> io::Result<Reply> {
    start_with(
        shared,
        agent,
        terminal,
        replace_terminal,
        client::launch::dispatch,
    )
}

fn start_with(
    shared: &Shared,
    agent: Option<Agent>,
    terminal: String,
    replace_terminal: Option<String>,
    dispatch: impl FnOnce(&Shared, Request) -> io::Result<Reply>,
) -> io::Result<Reply> {
    let _one = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    let (root, replaced) = {
        let host = lock(shared)?;
        let w = &host.workspace;
        // A successful replacement retried after losing its reply now names an old target.
        if w.terminals.iter().any(|t| t.id == terminal) {
            return Ok(Reply::Workspace(host.snapshot()));
        }
        let previous = match (w.manager(), replace_terminal.as_deref()) {
            (Manager::Up { .. }, None) => return Ok(Reply::Workspace(host.snapshot())),
            (Manager::Up { terminal, .. }, Some(id)) if terminal.id == id => w.terminal_tab(id),
            (_, Some(_)) => {
                return Err(io::Error::other(t!(
                    "总管的对话已变化，请重新确认要结束的对话"
                )))
            }
            // Remove the previous, stopped tab after a restart or resume.
            (_, None) => w.tabs.iter().rev().find(|t| t.space == MANAGER_SPACE),
        };
        let close = if let Some(tab) = previous {
            let held = w.tab_terminals(&tab.id);
            if held.len() != 1 {
                return Err(io::Error::other(t!(
                    "这个标签里的画面刚变了，再确认一次要关掉哪些"
                )));
            }
            Some(Edit::CloseTab {
                id: tab.id.clone(),
                expect: Some(held),
            })
        } else {
            None
        };
        (host.store.folder()?, close)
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
    dispatch(shared, request)?;
    if let Some(close) = replaced {
        client::edit::edit(shared, close, None)?;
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
