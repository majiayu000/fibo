//! Handles the launch request.
use super::*;
use crate::store::NamedWrite;

mod agent_tab;
mod desktop;
mod pass_on;
pub(in crate::host) use agent_tab::AgentTab;
pub(super) use desktop::agent_command;

// Git already serializes worktree creation. A phone checks the receipt again
// while this lock is held, without queuing on an unfinished Git checkout.
static PHONE_WORKTREE: Mutex<()> = Mutex::new(());

/// Checkout releases the host lock while Git runs, before the launch gate
/// can protect the resulting terminal. Never wait for this mutex under Host.
pub(super) fn checking_out() -> bool {
    matches!(
        PHONE_WORKTREE.try_lock(),
        Err(std::sync::TryLockError::WouldBlock)
    )
}

enum Placement {
    Tab(fibo_core::model::Tab),
    Split {
        tab: String,
        target: String,
        axis: fibo_core::layout::Axis,
    },
}

pub(in crate::host) fn dispatch(shared: &Shared, request: Request) -> io::Result<Reply> {
    if let Request::PassOn(ask) = request {
        return pass_on::dispatch(shared, ask);
    }
    dispatch_with(shared, request, pty::spawn_with_token)
}

fn dispatch_with(
    shared: &Shared,
    request: Request,
    spawn: impl FnOnce(
        &[String],
        &Path,
        u16,
        u16,
        &str,
        &str,
        Option<&str>,
    ) -> io::Result<(term::Child, term::Master)>,
) -> io::Result<Reply> {
    let worktree_open = matches!(&request, Request::RemoteOpenWorktree { .. });
    let _phone_worktree = if worktree_open {
        match PHONE_WORKTREE.try_lock() {
            Ok(guard) => Some(guard),
            Err(std::sync::TryLockError::WouldBlock) => return Ok(Reply::RemoteOpenPending),
            Err(std::sync::TryLockError::Poisoned(error)) => Some(error.into_inner()),
        }
    } else {
        None
    };
    let (request, open, worktree_name) = match request {
        Request::RemoteOpen {
            request,
            fingerprint,
            launch: None,
        }
        | Request::RemoteOpenWorktree {
            request,
            fingerprint,
            launch: None,
            ..
        } => {
            let host = if worktree_open {
                lock(shared)?
            } else {
                launch_gate::ready(shared, None)?
            };
            return Ok(repeat_open(&host, &request, &fingerprint, worktree_open)?
                .unwrap_or_else(|| Reply::Workspace(host.snapshot())));
        }
        Request::RemoteOpen {
            request,
            fingerprint,
            launch: Some(launch),
        } if matches!(*launch, Request::LaunchTab { .. }) => {
            (*launch, Some((request, fingerprint)), None)
        }
        Request::RemoteOpenWorktree {
            request,
            fingerprint,
            launch: Some(launch),
            name,
        } if matches!(
            *launch,
            Request::LaunchTab {
                task_to_start: None,
                ..
            }
        ) =>
        {
            (*launch, Some((request, fingerprint)), Some(name))
        }
        Request::RemoteOpen { .. } | Request::RemoteOpenWorktree { .. } => {
            return Err(io::Error::other(
                "remote open requires a launch tab request",
            ));
        }
        request => (request, None, None),
    };
    let desktop_id;
    let mut desktop = None;
    let (launch, mut placement, task_to_start) = match request {
        Request::OpenTerminal {
            launch,
            cwd_source,
            place,
            tab,
        } => {
            let Request::Launch {
                id, start: None, ..
            } = launch.as_ref()
            else {
                return Err(io::Error::other("open terminal requires a plain launch"));
            };
            desktop_id = RequestId {
                client: "desktop-open".into(),
                id: id.clone(),
            };
            let write = NamedWrite::new(
                &desktop_id,
                ("desktop-open", &launch, &cwd_source, &place, &tab),
            )?;
            let placement = desktop::placement(*place, tab, id, cwd_source.as_deref())?;
            desktop = Some((write, cwd_source));
            (*launch, Some(placement), None)
        }
        Request::LaunchTab {
            launch,
            tab,
            task_to_start,
        } => (*launch, Some(Placement::Tab(tab)), task_to_start),
        Request::LaunchTaskSplit {
            launch,
            tab,
            target,
            axis,
            task,
        } => (
            *launch,
            Some(Placement::Split { tab, target, axis }),
            Some(task),
        ),
        launch => (launch, None, None),
    };
    match launch {
        Request::Launch {
            id,
            mut space,
            argv,
            mut cwd,
            cols,
            rows,
            scheme,
            colors,
            start,
        } => {
            if let Some(Placement::Tab(tab)) = &placement {
                let own_terminal = matches!(
                    &tab.layout,
                    Some(fibo_core::layout::Layout::Leaf(terminal)) if terminal == &id
                );
                if tab.space != space || !own_terminal {
                    return Err(io::Error::other("launch tab must contain its new terminal"));
                }
            }
            let placed = placement.is_some();
            let colors = colors.unwrap_or(scheme.colors());
            geometry(cols, rows)?;
            let mut host = if worktree_open {
                lock(shared)?
            } else {
                launch_gate::ready(shared, None)?
            };
            if let Some((request, fingerprint)) = &open {
                if let Some(reply) = repeat_open(&host, request, fingerprint, worktree_open)? {
                    return Ok(reply);
                }
            }
            if let (Some((write, source)), Some(place)) = (&desktop, &mut placement) {
                if let Some(reply) = desktop::resolve(
                    &host,
                    *write,
                    source.as_deref(),
                    place,
                    &mut space,
                    &mut cwd,
                )? {
                    return Ok(reply);
                }
            }
            let worktree = if let (Some(name), Some((request, _))) = (&worktree_name, &open) {
                if start.as_ref().is_none_or(|start| start.resume.is_some()) {
                    return Err(io::Error::other(t!(
                        "请在已选空间里用 Agent 新开会话，再建 worktree"
                    )));
                }
                let dir = host
                    .workspace
                    .spaces
                    .iter()
                    .find(|entry| entry.id == space)
                    .map(|entry| entry.cwd.clone())
                    .ok_or_else(|| io::Error::other(t!("这个空间已经不在了")))?;
                Some((name, request, dir))
            } else {
                None
            };
            let applied = if let Some((write, _)) = desktop {
                Some(crate::store::AppliedRequest {
                    write,
                    space: None,
                    outcome_version: None,
                    opening: None,
                    closing: None,
                })
            } else {
                open.as_ref()
                    .map(|(request, fingerprint)| -> io::Result<_> {
                        Ok(crate::store::AppliedRequest {
                            write: NamedWrite::new(request, ("open", worktree_open, fingerprint))?,
                            space: None,
                            outcome_version: None,
                            opening: Some((fingerprint.as_str(), id.as_str(), worktree_open)),
                            closing: None,
                        })
                    })
                    .transpose()?
            };
            // Only this host can check a remote folder. Ordinary launches may fall back
            // to the space or home, but a resume belongs to the original directory.
            // A resend is matched by what was asked, which the folder fallback never changes.
            let asked = cwd.clone();
            let resuming = start.as_ref().is_some_and(|s| s.resume.is_some());
            let cwd = if worktree.is_some() || resuming {
                cwd
            } else {
                super::start_dir::start_dir(&host.workspace, &space, cwd)
            };
            if let Some(existing) = host.workspace.terminals.iter().find(|s| s.id == id) {
                let same_dir = existing.cwd == asked || existing.cwd == cwd;
                if worktree.is_some()
                    || existing.argv != argv
                    || !same_dir
                    || existing.space != space
                {
                    return Err(io::Error::other(
                        "launch ID was already used with different arguments",
                    ));
                }
                if existing.pid.is_none() {
                    return Err(io::Error::other(
                        existing.error.as_deref().unwrap_or(t!("终端启动结果未知")),
                    ));
                }
                // Replays keep whichever tab now owns the terminal. An older launcher
                // may have started this exact terminal before failing to place it.
                let next = if placed && host.workspace.terminal_tab(&id).is_none() {
                    // Only LaunchTab supported completing an older standalone launch.
                    let Some(Placement::Tab(tab)) = placement else {
                        return Err(io::Error::other(t!("画面不存在")));
                    };
                    if existing.state != ProcessState::Running || host.closed.contains_key(&id) {
                        return Err(io::Error::other(t!("画面不存在")));
                    }
                    let mut next = host.workspace.clone();
                    place_tab(&mut next, tab)?;
                    Some(next)
                } else {
                    None
                };
                if let Some(applied) = applied {
                    let next = next.unwrap_or_else(|| host.workspace.clone());
                    host.commit_applying(next, Some(applied))?;
                    return opened_tab(&host.workspace, &id);
                }
                if let Some(next) = next {
                    host.commit(next)?;
                }
                return Ok(Reply::Workspace(host.snapshot()));
            }
            let valid_dir = Path::new(&cwd).is_absolute() && Path::new(&cwd).is_dir();
            if resuming && !valid_dir {
                return Err(io::Error::other(t!("这段对话的目录已经不在了")));
            }
            if id.is_empty() || argv.is_empty() || argv[0].is_empty() || !valid_dir {
                return Err(io::Error::other(
                    "launch needs an ID, argv and an absolute existing working directory",
                ));
            }
            super::worktrees::check_launch(Path::new(&cwd))?;
            let mut vt = Vt::new(cols, rows)?;
            vt.set_colors(colors)?;
            let replies = Arc::new(Mutex::new(Vec::new()));
            let out = Arc::clone(&replies);
            vt.on_reply(move |bytes| {
                if let Ok(mut out) = out.lock() {
                    out.extend_from_slice(bytes);
                }
            })?;
            let cell = CellPixels::default();
            vt.answer_queries(cell.clone())?;
            let mut terminal = Terminal {
                id: id.clone(),
                space,
                argv,
                cwd,
                pid: None,
                state: ProcessState::Starting,
                exit_code: None,
                error: None,
            };
            let start = start.map(|s| AgentStart {
                at: fibo_core::content::now(),
                ..s
            });
            let prepare = |w: &Workspace, terminal: &Terminal| {
                prepare(
                    w,
                    terminal,
                    placement.as_ref(),
                    task_to_start.as_deref(),
                    start.as_ref(),
                )
            };
            let next = if let Some((name, request, dir)) = &worktree {
                // Validate placement before Git, then recheck the space immediately
                // before it writes and again before reserving the PTY launch.
                prepare(&host.workspace, &terminal)?;
                host.store
                    .started(applied.as_ref().expect("a named checkout").write)?;
                drop(host);
                let mut git_started = false;
                terminal.cwd =
                    match super::new_worktree::make_in_space(&terminal.cwd, name, dir, || {
                        worktree_space_is(&lock(shared)?.workspace, &terminal.space, dir)?;
                        git_started = true;
                        Ok(())
                    }) {
                        Ok(path) => path,
                        Err(error) if git_started => {
                            // The cleanup of a failed checkout is best effort. Keep
                            // the started receipt until the user checks for leftovers.
                            log::warn!("worktree checkout did not finish: {error}");
                            return Ok(Reply::RemoteOpenInterrupted);
                        }
                        Err(error) => {
                            lock(shared)?
                                .store
                                .finished(request, Some(&error.to_string()))?;
                            return Err(error);
                        }
                    };
                host = match launch_gate::ready(shared, None) {
                    Ok(host) => host,
                    Err(error) => return Ok(retained_worktree(None, &terminal.cwd, error)),
                };
                let ready = (|| {
                    worktree_space_is(&host.workspace, &terminal.space, dir)?;
                    if host.workspace.terminals.iter().any(|t| t.id == id) {
                        return Err(io::Error::other("launch ID was already used"));
                    }
                    if !Path::new(&terminal.cwd).is_dir() {
                        return Err(io::Error::other(t!("目录不存在")));
                    }
                    super::worktrees::check_launch(Path::new(&terminal.cwd))?;
                    prepare(&host.workspace, &terminal)
                })();
                match ready {
                    Ok(next) => next,
                    Err(error) => {
                        return Ok(retained_worktree(
                            Some((&mut host.store, request)),
                            &terminal.cwd,
                            error,
                        ));
                    }
                }
            } else {
                prepare(&host.workspace, &terminal)?
            };
            let staged = if placed {
                Some((host.workspace.revision, next))
            } else {
                host.commit(next)?;
                None
            };
            let _launch = launch_gate::begin(&mut host, &id);
            drop(host);
            // Neither spawn, duplicating the PTY nor cancelling/reaping a failed start
            // may hold the host mutex.
            let hook_token = uuid::Uuid::new_v4().simple().to_string();
            let result = spawn(
                &terminal.argv,
                Path::new(&terminal.cwd),
                cols,
                rows,
                &id,
                colors.colorfgbg(),
                Some(&hook_token),
            )
            .and_then(|(mut child, master)| {
                match master
                    .reader()
                    .and_then(|r| Ok((r, Input::start(&master, &id)?)))
                {
                    Ok((reader, input)) => Ok((child, master, reader, input)),
                    Err(error) => {
                        cancel_start(&mut child, &master);
                        Err(error)
                    }
                }
            });
            let mut host = match lock(shared) {
                Ok(host) => host,
                Err(error) if worktree_open => {
                    if let Ok((mut child, master, _, _)) = result {
                        cancel_start(&mut child, &master);
                    }
                    return Ok(retained_worktree(None, &terminal.cwd, error));
                }
                Err(error) => return Err(error),
            };
            let (mut child, master, reader, input) = match result {
                Ok(result) => result,
                Err(error) => {
                    if let Some((_, request, _)) = &worktree {
                        return Ok(retained_worktree(
                            Some((&mut host.store, request)),
                            &terminal.cwd,
                            error,
                        ));
                    }
                    if !placed {
                        failed(&mut host, &id, &error)?;
                    }
                    return Err(error);
                }
            };
            let pid = child.id();
            let commit = (|| {
                let mut next = match staged {
                    Some((revision, next)) if revision == host.workspace.revision => next,
                    Some(_) => prepare(&host.workspace, &terminal)?,
                    None => host.workspace.clone(),
                };
                let session = next
                    .terminals
                    .iter_mut()
                    .find(|t| t.id == id && t.state == ProcessState::Starting)
                    .ok_or_else(|| io::Error::other("launch reservation no longer exists"))?;
                session.pid = Some(pid);
                session.state = ProcessState::Running;
                host.commit_applying(next, applied)
            })();
            if let Err(e) = commit {
                let reply = if let Some((_, request, _)) = &worktree {
                    Ok(retained_worktree(
                        Some((&mut host.store, request)),
                        &terminal.cwd,
                        e,
                    ))
                } else {
                    if !placed {
                        if let Err(also) = failed(&mut host, &id, &e) {
                            log::warn!("terminal {id}: could not record its failed start: {also}");
                        }
                    }
                    Err(e)
                };
                drop(host);
                cancel_start(&mut child, &master);
                return reply;
            }
            let started = host
                .workspace
                .agent_starts
                .contains_key(&id)
                .then(|| id.clone());
            let opened = open.is_some().then(|| id.clone());
            host.terminal_tokens.insert(id.clone(), hook_token);
            run_live(
                &mut host,
                shared,
                id,
                Live {
                    vt,
                    master,
                    input,
                    cols,
                    rows,
                    pid,
                    owner: None,
                    subscribers: HashMap::new(),
                    watchers: Default::default(),
                    exited: false,
                    drained: false,
                    status: None,
                    exit_code: None,
                    hung_up: false,
                    title: String::new(),
                    cell,
                    input_at: None,
                    marks: Default::default(),
                    reports: Default::default(),
                    pwd: String::new(),
                },
                reader,
                replies,
                Reaper::Child(child),
            );
            if let Some(id) = started {
                super::launch_probe::look_for_started(shared, &id);
            }
            match opened {
                Some(id) => opened_tab(&host.workspace, &id),
                None => Ok(Reply::Workspace(host.snapshot())),
            }
        }
        _ => Err(io::Error::other("launch tab requires a launch request")),
    }
}

fn worktree_space_is(workspace: &Workspace, id: &str, cwd: &str) -> io::Result<()> {
    if workspace
        .spaces
        .iter()
        .any(|space| space.id == id && space.cwd == cwd)
    {
        Ok(())
    } else {
        Err(io::Error::other(t!("这个空间已经不在了")))
    }
}

fn retained_worktree(
    receipt: Option<(&mut Store, &RequestId)>,
    cwd: &str,
    error: io::Error,
) -> Reply {
    let why = error.to_string();
    let reason = t!("新 worktree 已建在 {cwd}，但终端没有启动：{why}", cwd, why);
    if let Some((store, request)) = receipt {
        if let Err(error) = store.retain_worktree(request, &reason) {
            // The existing started receipt still prevents a replay.
            log::warn!("could not record the retained worktree: {error}");
        }
    }
    Reply::RemoteOpenRetained { reason }
}

/// Build against the current workspace again if a concurrent edit landed during spawn.
fn prepare(
    workspace: &Workspace,
    terminal: &Terminal,
    placement: Option<&Placement>,
    task: Option<&str>,
    start: Option<&AgentStart>,
) -> io::Result<Workspace> {
    if !workspace.spaces.iter().any(|s| s.id == terminal.space) {
        return Err(io::Error::other("space not found"));
    }
    if let Some(task) = task {
        check_task_start(workspace, task)?;
    }
    if let Some(start) = start {
        check_resume(workspace, start)?;
    }
    let mut next = workspace.clone();
    next.terminals.push(terminal.clone());
    if let Some(start) = start {
        next.agent_starts.insert(terminal.id.clone(), start.clone());
    }
    match placement {
        Some(Placement::Tab(tab)) => place_tab(&mut next, tab.clone())?,
        Some(Placement::Split { tab, target, axis }) => {
            if !next
                .terminal_tab(target)
                .is_some_and(|current| current.id == *tab && current.space == terminal.space)
            {
                return Err(io::Error::other(t!("画面不存在")));
            }
            if let Some(task) = task {
                next.edit(Edit::SetPendingTask {
                    terminal: terminal.id.clone(),
                    task: Some(task.to_owned()),
                })
                .map_err(io::Error::other)?;
            }
            next.edit(Edit::SplitPane {
                target: target.clone(),
                terminal: terminal.id.clone(),
                axis: *axis,
                before: false,
                share: 5000,
                forced: true,
            })
            .map_err(io::Error::other)?;
            wake_space(&mut next, &terminal.space)?;
        }
        None => {}
    }
    Ok(next)
}

fn repeat_open(
    host: &Host,
    request: &RequestId,
    fingerprint: &str,
    worktree: bool,
) -> io::Result<Option<Reply>> {
    let Some((original, terminal)) = host.store.open_receipt(request)? else {
        let write = NamedWrite::new(request, ("open", worktree, fingerprint))?;
        let first = match host.store.replay(write) {
            // A previous host could leave a checkout without a verifiable
            // fingerprint. Keep the phone's request pending for manual review.
            Err(e) if worktree && e.kind() == io::ErrorKind::Unsupported => {
                return Ok(Some(Reply::RemoteOpenInterrupted));
            }
            result => result?,
        };
        if let Some(first) = first {
            let Err(error) = first else {
                return Err(io::Error::other(t!("没有找到原来的启动结果，请核对终端")));
            };
            if let Some(reason) = Store::retained_worktree_reason(&error) {
                return if worktree {
                    Ok(Some(Reply::RemoteOpenRetained {
                        reason: reason.to_owned(),
                    }))
                } else {
                    Err(io::Error::other(reason.to_owned()))
                };
            }
            if worktree && error == crate::store::REQUEST_UNSURE {
                return Ok(Some(Reply::RemoteOpenInterrupted));
            }
            return Err(io::Error::other(error));
        }
        return Ok(None);
    };
    if original != fingerprint {
        return Err(io::Error::other(
            "launch ID was already used with different arguments",
        ));
    }
    opened_tab(&host.workspace, &terminal).map(Some)
}

fn opened_tab(workspace: &Workspace, terminal: &str) -> io::Result<Reply> {
    let tab = workspace
        .terminal_tab(terminal)
        .ok_or_else(|| io::Error::other(t!("画面不存在")))?;
    Ok(Reply::RemoteOpened {
        terminal: terminal.to_owned(),
        tab: tab.id.clone(),
        space: tab.space.clone(),
    })
}

/// Both launch paths record the same start under the host lock. Once a terminal
/// is associated, its running conversation takes over from that start record.
fn check_task_start(w: &Workspace, id: &str) -> io::Result<()> {
    use fibo_core::status::{live_terminal, task_state};

    let task = w
        .tasks
        .iter()
        .find(|t| t.id == id)
        .ok_or_else(|| io::Error::other(t!("这个待办不在了")))?;
    if task_state(w, task, fibo_core::time::now()).closed() {
        return Err(io::Error::other(t!("这个待办已经收尾，没有启动新对话")));
    }
    let binding = w
        .agent_sessions
        .iter()
        .any(|s| s.task.as_deref() == Some(id) && live_terminal(w, s).is_some());
    let starting = w.agent_starts.keys().any(|terminal| {
        w.terminal_task(terminal).is_some_and(|task| task.id == id)
            && w.terminals.iter().any(|t| {
                &t.id == terminal
                    && matches!(t.state, ProcessState::Starting | ProcessState::Running)
            })
    });
    if binding || starting {
        return Err(io::Error::other(t!(
            "这个待办已有对话在启动或运行，请刷新后打开它"
        )));
    }
    Ok(())
}

fn check_resume(workspace: &Workspace, start: &AgentStart) -> io::Result<()> {
    let Some(resume) = &start.resume else {
        return Ok(());
    };
    let running = workspace.agent_sessions.iter().any(|session| {
        session.runtime == start.agent
            && &session.cli_session_id == resume
            && fibo_core::status::live_terminal(workspace, session).is_some()
    });
    let starting = workspace.agent_starts.iter().any(|(id, other)| {
        other.agent == start.agent
            && other.resume.as_ref() == Some(resume)
            && workspace.terminals.iter().any(|terminal| {
                &terminal.id == id
                    && matches!(
                        terminal.state,
                        ProcessState::Starting | ProcessState::Running
                    )
            })
    });
    if running || starting {
        return Err(io::Error::other(t!(
            "这段对话已在运行或正在恢复，请打开原来的画面"
        )));
    }
    Ok(())
}

fn place_tab(next: &mut Workspace, tab: fibo_core::model::Tab) -> io::Result<()> {
    // A tab opened from the phone is visible again. Keep the quiet bit in the same
    // transaction so a refused launch cannot wake a space without opening anything.
    wake_space(next, &tab.space)?;
    next.edit(Edit::CreateTab { tab }).map_err(io::Error::other)
}

fn wake_space(next: &mut Workspace, space: &str) -> io::Result<()> {
    if next.space_quiet(space) {
        next.edit(Edit::SetSpaceQuiet {
            id: space.to_owned(),
            quiet: false,
        })
        .map_err(io::Error::other)?;
    }
    Ok(())
}

fn cancel_start(child: &mut term::Child, master: &term::Master) {
    // The PTY can already have a foreground job distinct from its shell. Both groups
    // still belong to this just-started terminal, and the child has not been reaped.
    let shell = child.id() as i32;
    if let Some(group) = master.foreground_group().filter(|group| *group != shell) {
        let _ = fibo_platform::process::kill_group(group);
    }
    let _ = fibo_platform::process::kill_group(shell);
    let _ = child.kill();
    let _ = child.wait();
}

/// A start that went wrong after its row was written: the row says so, rather than staying
/// 启动中 until the host restarts while a resend of the same ID only hears
/// 终端启动结果未知.
fn failed(host: &mut Host, id: &str, error: &io::Error) -> io::Result<()> {
    let mut next = host.workspace.clone();
    if let Some(t) = next.terminals.iter_mut().find(|t| t.id == id) {
        t.state = ProcessState::Failed;
        t.pid = None;
        t.error = Some(error.to_string());
    }
    host.commit(next)
}

#[cfg(test)]
mod tests;
