//! `Request::Edit`: one change to the workspace, and what a resend of it gets.
use super::*;
mod closing;
use crate::store::{AppliedRequest, NamedWrite};
use fibo_core::{
    layout::Layout,
    model::{Space, Workspace},
    protocol::RequestId,
};

/// Each edit names the objects it changes and, where it depends on what its sender saw,
/// says so itself (`Edit::SetOutcome`'s `seen`); the workspace revision moves with every
/// line an Agent writes and is never a precondition. A named edit takes effect once: a
/// resend gets the first outcome back, the workspace now if it was applied.
pub(in crate::host) fn edit(
    shared: &Shared,
    edit: Edit,
    request: Option<RequestId>,
) -> io::Result<Reply> {
    let request = request
        .as_ref()
        .map(|id| NamedWrite::new(id, ("edit", &edit)))
        .transpose()?;
    // A close must still be able to capture/stop the live child, including a pane
    // placed by the in-flight launch. Ordinary edits may proceed during spawn.
    let mut host = match &edit {
        Edit::CloseTab { .. }
        | Edit::ClosePane { .. }
        | Edit::AcceptReview { .. }
        | Edit::CloseCompleted { .. }
        | Edit::CloseTaskPane { .. }
        | Edit::DeleteSpace(_) => launch_gate::ready(shared, None)?,
        _ => lock(shared)?,
    };
    if let Some(answer) = replay(&mut host, request)? {
        return Ok(answer);
    }
    let run = match &edit {
        Edit::AcceptReview { run: Some(run), .. }
        | Edit::CloseCompleted { run, .. }
        | Edit::CloseTaskPane { run, .. } => Some(run),
        _ => None,
    };
    let owner = if let Some(run) = run {
        let observed = agent_run::observe_run(host, run);
        host = launch_gate::ready(shared, None)?;
        // The first sender or a retry might have settled during the process scan.
        if let Some(answer) = replay(&mut host, request)? {
            return Ok(answer);
        }
        observed?
    } else {
        None
    };
    let result = if run.is_none() || owner.is_some() {
        apply(&mut host, edit, request, owner)?
    } else {
        Err(t!("原来的 Agent 已变化，已保留画面，请刷新后再操作").into())
    };
    let refused = match result {
        Ok(reply) => return Ok(reply),
        Err(refused) => refused,
    };
    if let Some(r) = request {
        host.store.record_result(r, &refused)?;
    }
    Err(io::Error::other(refused))
}

fn replay(host: &mut Host, request: Option<NamedWrite<'_>>) -> io::Result<Option<Reply>> {
    let Some(r) = request else {
        return Ok(None);
    };
    let Some(first) = host.store.replay(r)? else {
        return Ok(None);
    };
    if first.is_err() {
        if let Some(pending) = host.store.pending_close(r.id)? {
            closing::finish(host, pending, Some(r.id), closing::Delivery::Replay)?;
            return Ok(Some(Reply::Workspace(host.snapshot())));
        }
    }
    first
        .map(|()| Some(Reply::Workspace(host.snapshot())))
        .map_err(io::Error::other)
}

/// Read, validate and apply the decision under the same lock as native edits.
pub(super) fn decide_outcome(
    shared: &Shared,
    edit: Edit,
    seen_version: &str,
    request: Option<RequestId>,
    run: Option<AgentRun>,
) -> io::Result<Reply> {
    let request = request
        .as_ref()
        .map(|id| NamedWrite::new(id, ("decide", &edit, seen_version, &run)))
        .transpose()?;
    let mut host = lock(shared)?;
    let version = |w: &Workspace| match &edit {
        Edit::SetOutcome {
            id, seen: Some(_), ..
        }
        | Edit::SnoozeSession { id, .. } => w.session_outcome_version(id),
        Edit::SetTaskOutcome {
            id, seen: Some(_), ..
        }
        | Edit::CompleteLinkedTodo { id, .. }
        | Edit::SnoozeTask { id, .. } => w.task_outcome_version(id),
        _ => None,
    };
    let outcome = |w: &Workspace| match &edit {
        Edit::SetOutcome { id, .. } | Edit::SnoozeSession { id, .. } => w
            .agent_sessions
            .iter()
            .find(|s| &s.id == id)
            .map(|s| s.outcome.clone()),
        Edit::SetTaskOutcome { id, .. } | Edit::CompleteLinkedTodo { id, .. } => {
            w.task_outcomes.get(id).cloned()
        }
        _ => None,
    };
    let replay = |host: &Host| -> io::Result<Option<Reply>> {
        if let Some(request) = request {
            if let Some(first) = host.store.replay(request)? {
                first.map_err(io::Error::other)?;
                let applied = host.store.outcome_version(request.id)?;
                let current = applied.as_ref().and_then(|applied| {
                    (version(&host.workspace).as_ref() == Some(applied))
                        .then(|| outcome(&host.workspace))
                        .flatten()
                });
                return Ok(Some(Reply::OutcomeApplied {
                    version: applied,
                    current,
                }));
            }
        }
        Ok(None)
    };
    if let Some(reply) = replay(&host)? {
        return Ok(reply);
    }
    let same_run = if let Some(run) = run {
        let process = agent_run::observe_run(host, &run);
        host = lock(shared)?;
        if let Some(reply) = replay(&host)? {
            return Ok(reply);
        }
        matches!(&edit, Edit::SetOutcome { id, outcome: Outcome::Completed, .. } if *id == run.session)
            && process?.is_some_and(|owner| host.live_run(&run) == Some(owner))
    } else {
        true
    };
    let mut next = host.workspace.clone();
    let result = if !same_run {
        Err(t!("原来的 Agent 已变化，已保留画面，请刷新后再操作").into())
    } else if version(&host.workspace).as_deref() == Some(seen_version) {
        next.edit(edit.clone())
    } else {
        Err(t!("这次看到的结局已变，请刷新后再操作").into())
    };
    if let Err(reason) = result {
        if let Some(request) = request {
            host.store.record_result(request, &reason)?;
        }
        return Err(io::Error::other(reason));
    }
    // A no-op did not give the phone ownership of the existing decision.
    let version = version(&next).filter(|version| version != seen_version);
    let applied = request.map(|write| AppliedRequest {
        write,
        space: None,
        outcome_version: version.as_deref(),
        opening: None,
        closing: None,
    });
    let current = version.as_ref().and_then(|_| outcome(&next));
    host.commit_applying(next, applied)?;
    Ok(Reply::OutcomeApplied { version, current })
}

/// Resolves folder reuse and the original request target under the same lock as edits.
pub(super) fn add_folder_space(
    shared: &Shared,
    path: &str,
    request: Option<RequestId>,
) -> io::Result<Reply> {
    let request = request
        .as_ref()
        .map(|id| NamedWrite::new(id, ("folder", path)))
        .transpose()?;
    let replay_space = |host: &Host, request: NamedWrite<'_>| -> io::Result<Option<Reply>> {
        let Some(first) = host.store.replay(request)? else {
            return Ok(None);
        };
        first.map_err(io::Error::other)?;
        let target = host.store.addspace_target(request.id)?;
        let space = target.and_then(|id| host.workspace.spaces.iter().find(|s| s.id == id));
        space
            .cloned()
            .map(|s| Some(Reply::Space(s)))
            .ok_or_else(|| io::Error::other(t!("空间不存在")))
    };
    if let Some(request) = request {
        let host = lock(shared)?;
        if let Some(reply) = replay_space(&host, request)? {
            return Ok(reply);
        }
    }
    // A disconnected volume must not block a reply to a settled request or
    // hold the workspace lock. A concurrent add may settle during metadata().
    let path = std::path::Path::new(path);
    let metadata = path.metadata();
    let mut host = lock(shared)?;
    if let Some(request) = request {
        if let Some(reply) = replay_space(&host, request)? {
            return Ok(reply);
        }
    }
    let refused = |host: &mut Host, reason: String| -> io::Result<Reply> {
        if let Some(request) = request {
            host.store.record_result(request, &reason)?;
        }
        Err(io::Error::other(reason))
    };
    match metadata {
        Ok(meta) if meta.is_dir() => {}
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => return refused(&mut host, t!("目录不存在").into()),
    }
    let cwd = path.to_string_lossy().trim_end_matches('/').to_owned();
    if let Some(space) = (host.workspace.spaces.iter())
        .find(|s| s.cwd.trim_end_matches('/') == cwd)
        .cloned()
    {
        if let Some(request) = request {
            host.store.record_existing_space(request, &space.id)?;
        }
        return Ok(Reply::Space(space));
    }
    let space = Space {
        id: uuid::Uuid::new_v4().simple().to_string(),
        name: path
            .file_name()
            .map_or_else(|| cwd.clone(), |n| n.to_string_lossy().into_owned()),
        cwd,
    };
    let mut next = host.workspace.clone();
    if let Err(reason) = next.edit(Edit::AddSpace(space.clone())) {
        return refused(&mut host, reason);
    }
    let applied = request.map(|write| AppliedRequest {
        write,
        space: Some(&space.id),
        outcome_version: None,
        opening: None,
        closing: None,
    });
    host.commit_applying(next, applied)?;
    Ok(Reply::Space(space))
}

/// The inner error refuses the edit for good: a resend gets it again. The outer one (the
/// store, the index) did not get as far as deciding.
fn apply(
    host: &mut Host,
    mut edit: Edit,
    request: Option<NamedWrite<'_>>,
    owner: Option<(u32, u64)>,
) -> io::Result<Result<Reply, String>> {
    if let Edit::SaveSessionTask { session, task } = &mut edit {
        let Some(s) = host
            .workspace
            .agent_sessions
            .iter()
            .find(|s| &s.id == session)
        else {
            return Ok(Err(t!("会话不存在").into()));
        };
        task.description = host.index.original_words(&s.transcript)?;
        if task.description.is_empty() {
            return Ok(Err(t!("已索引内容没有用户原话，不能建立待办").into()));
        }
        if host
            .workspace
            .content
            .get(session)
            .is_some_and(|c| c.partial_history)
        {
            task.description
                .push_str(t!("\n\n（历史仅覆盖索引尾段及之后的增量；此前要求未知。）"));
        }
    }
    // Judge a CLI split when it takes effect. Another CLI may have changed
    // these dimensions after the first one chose where to put its Agent.
    if let Edit::SplitPane {
        target,
        terminal,
        axis,
        share,
        forced: false,
        ..
    } = &edit
    {
        if let Some(tab) = host.workspace.terminal_tab(target) {
            let panes = host.workspace.tab_terminals(&tab.id).len();
            if let Err(reason) = Layout::automatic_split_capacity(panes) {
                return Ok(Err(reason));
            }
        }
        let (cols, rows) = match split_room(host, target, *axis, *share) {
            Ok(size) => size,
            Err(e) => return Ok(Err(e.to_string())),
        };
        let starts_agent = host.workspace.terminals.iter().any(|pane| {
            pane.id == *terminal && fibo_core::agent::Agent::named_in_command(&pane.argv).is_some()
        });
        if starts_agent {
            if let Err(reason) = Layout::agent_pane_fits(cols, rows) {
                return Ok(Err(reason));
            }
        }
    }
    // Closing a tab or a pane ends what ran in it; placement alone never does.
    let stopped = match &edit {
        Edit::CloseTab { id, .. } => host.workspace.tab_terminals(id),
        Edit::ClosePane { terminal } => vec![terminal.clone()],
        Edit::AcceptReview { run: Some(run), .. }
        | Edit::CloseCompleted { run, .. }
        | Edit::CloseTaskPane { run, .. } => {
            vec![run.terminal.clone()]
        }
        // The model checks these exact targets before we capture any stop plan.
        Edit::DeleteSpace(removal) => removal.tabs.values().flatten().cloned().collect(),
        _ => Vec::new(),
    };
    // Nothing may enter this PTY after its input count has been checked.
    // A paste still awaiting Enter is also a pending write.
    let _pause = if owner.is_some() {
        let pause = match stopped.first().and_then(|id| host.terminals.get(id)) {
            Some(terminal) => lock(terminal)?.input.pause_if_idle()?,
            None => None,
        };
        if pause.is_none() {
            return Ok(Err(t!("终端有新输入或关闭条件已变化，已保留画面").into()));
        }
        pause
    } else {
        None
    };
    let snapshot = match &edit {
        Edit::AcceptReview { run, .. } => Some(host.review_snapshot(run.as_ref())?),
        Edit::CloseCompleted { run, .. } | Edit::CloseTaskPane { run, .. } => {
            Some(host.review_snapshot(Some(run))?)
        }
        _ => None,
    };
    let mut next = host.workspace.clone();
    if let Err(e) = next.edit_with_snapshot(edit, snapshot.as_ref()) {
        return Ok(Err(e));
    }
    super::last_dir::remember(host, &stopped, &mut next);
    let pending = closing::capture(host, &stopped)?;
    // A suspended CLI can still be a live descendant while an unrelated
    // foreground job now owns the PTY. Check the plan we would actually send.
    if fibo_platform::process::FOREGROUND_GROUPS
        && owner.is_some_and(|identity| {
            !pending
                .as_ref()
                .is_some_and(|close| closing::owns_foreground(close, identity))
        })
    {
        return Ok(Err(
            t!("终端的前台任务已变化，已保留画面，请刷新后再操作").into()
        ));
    }
    // Legacy callers have no receipt to replay, but their stop still has to survive a host restart.
    let local_request = (request.is_none() && pending.is_some()).then(RequestId::fresh);
    let request = request.or(local_request
        .as_ref()
        .map(|id| NamedWrite::new(id, ("local-close", &stopped)))
        .transpose()?);
    let applied = request.map(|write| AppliedRequest {
        write,
        space: None,
        outcome_version: None,
        opening: None,
        closing: pending.as_ref(),
    });
    host.commit_applying(next, applied)?;
    if let Some(pending) = pending {
        closing::finish(
            host,
            pending,
            request.map(|r| r.id),
            closing::Delivery::First,
        )?;
    }
    Ok(Ok(Reply::Workspace(host.snapshot())))
}
