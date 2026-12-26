//! A plain remote terminal. Its receipt describes the user's intent before the
//! host chooses a directory, not the state of the parent shell at retry time.
use super::*;

/// Resolve once before a desktop launch, so a retry with the same terminal id
/// carries exactly the same argv even for templates with a fresh UUID.
pub(in crate::host::client) fn agent_command(
    workspace: &Workspace,
    agent: fibo_core::agent::Agent,
    resume: Option<&str>,
) -> io::Result<Reply> {
    let revision = fibo_core::agent::generation();
    if agent.spec().is_none() {
        return Err(io::Error::other(t!("这个 Agent 已经不在了，没有启动")));
    }
    let command = match resume {
        None => agent.command(),
        Some(id) => {
            let session = workspace
                .agent_sessions
                .iter()
                .find(|s| s.runtime == agent && s.id == id)
                .ok_or_else(|| io::Error::other(t!("Agent 会话不存在")))?;
            workspace.resume_command(session)
        }
    };
    if fibo_core::agent::generation() != revision {
        return Err(io::Error::other(t!("Agent 声明已更新，请重新选择")));
    }
    let argv =
        fibo_platform::shell::run_then_stay(&fibo_platform::shell::interactive(), &command, None);
    Ok(Reply::AgentCommand { command, argv })
}

pub(super) fn placement(
    place: Edit,
    tab: String,
    id: &str,
    source: Option<&str>,
) -> io::Result<Placement> {
    match place {
        Edit::CreateTab { tab: new } if new.id == tab && new.default_task.is_none() => {
            Ok(Placement::Tab(new))
        }
        Edit::SplitPane {
            target,
            terminal,
            axis,
            before: false,
            share: 5000,
            forced: true,
        } if terminal == id && source.is_none_or(|s| s == target) => {
            Ok(Placement::Split { tab, target, axis })
        }
        _ => Err(io::Error::other("invalid terminal placement")),
    }
}

/// Called under the launch gate. Only a matching open that is still in its
/// original tab may turn the request stream into a writable attachment.
pub(super) fn resolve(
    host: &Host,
    write: NamedWrite<'_>,
    source: Option<&str>,
    place: &mut Placement,
    space: &mut String,
    cwd: &mut String,
) -> io::Result<Option<Reply>> {
    let id = &write.id.id;
    if let Some(result) = host.store.replay(write)? {
        result.map_err(io::Error::other)?;
        let tab = match place {
            Placement::Tab(tab) => &tab.id,
            Placement::Split { tab, .. } => &*tab,
        };
        if !host
            .workspace
            .terminal_tab(id)
            .is_some_and(|t| t.id == *tab)
            || host.closed.contains_key(id)
            || !host
                .workspace
                .terminals
                .iter()
                .any(|t| t.id == *id && t.state == ProcessState::Running)
            || !host.terminals.contains_key(id)
        {
            return Err(io::Error::other(t!("画面不存在")));
        }
        return Ok(Some(Reply::Workspace(host.snapshot())));
    }
    if host.workspace.terminals.iter().any(|t| t.id == *id) {
        return Err(io::Error::other("launch ID was already used"));
    }
    if let Some(source) = source {
        if !host
            .workspace
            .terminal_tab(source)
            .is_some_and(|t| t.space == *space)
        {
            return Err(io::Error::other(t!("画面不存在")));
        }
        // The recorded directory is still useful after an intervening shell exit.
        if let Ok(dir) = super::super::last_dir::current(host, source) {
            *cwd = dir;
        }
    }
    if let Placement::Tab(tab) = place {
        if let Some(child) = narrower_space(&host.workspace.spaces, space, cwd) {
            space.clone_from(&child.id);
            tab.space.clone_from(space);
        }
    }
    Ok(None)
}
