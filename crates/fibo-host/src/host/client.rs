//! One client connection: request dispatch, typed input and handing the socket to a
//! newer host.
use super::*;
use fibo_platform::local;
pub(super) mod agent_control;
mod edit;
mod hook;
mod last_dir;
pub(super) mod launch;
mod modes;
mod new_worktree;
pub(super) mod once;
mod pictures;
mod plugins;
mod pr_status;
mod recover_terminal;
mod revert;
mod stop;
mod suggestion;
mod tool_rows;
mod turn_changes;
mod typing;
mod worktrees;
pub(super) use typing::*;

/// How long writing a reply may go without a byte taken before that client is given up. A
/// write that moves at all keeps going: another machine's window reads a 3 MB workspace
/// through an ssh forward that slows to tens of KB/s and stalls for seconds at a time, and
/// 5 seconds cut it off every time (2026-11-16). A client that stops reading holds only its
/// own thread meanwhile; no lock is held while a reply is written.
pub(super) const REPLY_STALL: Duration = Duration::from_secs(30);

/// Privilege tier of the local socket a client connected on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SocketRole {
    /// Full workbench control (`workbench.sock`).
    Admin,
    /// Dedicated hook-only endpoint (`hook.sock`): accepts `Request::Hook` alone.
    Hook,
}

#[cfg(test)]
pub(super) fn serve_client(stream: local::Stream, host: Shared, connection: u64) -> io::Result<()> {
    serve_client_with_role(stream, host, connection, SocketRole::Admin)
}

pub(super) fn serve_client_with_role(
    mut stream: local::Stream,
    host: Shared,
    connection: u64,
    role: SocketRole,
) -> io::Result<()> {
    if !stream.peer_is_this_account()? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "peer uid mismatch",
        ));
    }
    stream.set_write_timeout(Some(REPLY_STALL))?;
    let Some(split_workspace) = receive_client_hello(&mut stream)? else {
        send(
            &mut stream,
            CONTROL,
            &Reply::Error(format!("protocol major {MAJOR} required")),
        )?;
        return Ok(());
    };
    send(
        &mut stream,
        CONTROL,
        &Reply::Hello {
            major: MAJOR,
            instance: lock(&host)?.instance.clone(),
            build: BUILD.clone(),
        },
    )?;
    loop {
        let request = match request_frame(&mut stream)? {
            Ok(request) => request,
            Err(error) => {
                send(&mut stream, CONTROL, &Reply::Error(error))?;
                continue;
            }
        };
        if role == SocketRole::Hook && !matches!(request, Request::Hook { .. }) {
            send(
                &mut stream,
                CONTROL,
                &Reply::Error("hook socket accepts hook requests only".into()),
            )?;
            continue;
        }
        if matches!(request, Request::WatchRecognition) {
            return watch_recognition(stream, host, connection);
        }
        if matches!(request, Request::Subscribe) {
            return super::events::subscribe(stream, host, connection);
        }
        if matches!(request, Request::Diagnose) {
            let window = crate::diagnostics::window_pid(&stream);
            // Copy only the live terminal facts. Sampling never holds the workspace lock.
            if let Err(error) = crate::diagnostics::serve(&mut stream, window, || {
                let host = lock(&host)?;
                Ok(crate::diagnostics::terminal_facts(
                    &host.workspace,
                    &host.recognition.terminal_agents,
                ))
            }) {
                send(&mut stream, CONTROL, &Reply::Error(error.to_string()))?;
            }
            return Ok(());
        }
        if matches!(
            request,
            Request::ScanWorktrees | Request::ReclaimWorktree { .. }
        ) {
            let result = worktrees::run(&stream, &host, request);
            if !stream.is_open() {
                return Ok(());
            }
            return send(
                &mut stream,
                CONTROL,
                &result.unwrap_or_else(|e| Reply::Error(e.to_string())),
            );
        }
        if matches!(request, Request::Handoff) {
            return hand_over(stream, &host);
        }
        if let Request::Attach {
            id,
            takeover,
            watch,
            clipboard,
        } = request
        {
            let host_state = launch_gate::ready(&host, Some(&id))?;
            if let Some(terminal) = host_state.terminals.get(&id).cloned() {
                drop(host_state);
                if clipboard && !watch {
                    clipboard_asked(connection);
                }
                return attach(
                    stream,
                    terminal,
                    connection,
                    takeover && !watch,
                    watch,
                    host,
                    id,
                );
            }
            let reason = if host_state
                .workspace
                .terminals
                .iter()
                .any(|t| t.id == id && t.state == ProcessState::Exited)
            {
                tk!("进程已退出")
            } else {
                tk!("终端不存在")
            };
            drop(host_state);
            send(&mut stream, CONTROL, &Reply::Error(reason.into()))?;
            continue;
        }
        let (name, started) = (super::slow::name(&request), Instant::now());
        let result = super::brief::dispatch(&host, request);
        super::slow::request(&name, started);
        let reply = result.unwrap_or_else(|e| Reply::Error(e.to_string()));
        send_reply(&mut stream, &reply, split_workspace)?;
    }
}

/// A complete frame with an unsupported request is recoverable; a truncated frame is not.
pub(super) fn request_frame(stream: &mut local::Stream) -> io::Result<Result<Request, String>> {
    let (kind, bytes) = read_frame(stream)?;
    Ok(if kind == CONTROL {
        serde_json::from_slice(&bytes)
            .map_err(|error| format!("unsupported or invalid request: {error}"))
    } else {
        Err("expected control frame".into())
    })
}

/// A newer host takes over: every running terminal goes to it as a snapshot plus its PTY
/// descriptor, and this host exits without signalling the programs. Global and terminal
/// locks stay held from the snapshots onward, so no output is fed, no state is committed
/// and no terminal is started after the snapshots are taken.
pub(super) fn hand_over(stream: local::Stream, shared: &Shared) -> io::Result<()> {
    if !term::CAN_HAND_OVER {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "this system cannot hand a running terminal over",
        ));
    }
    hand_over_until(stream, shared, Instant::now() + Duration::from_secs(10))
}

fn hand_over_until(stream: local::Stream, shared: &Shared, deadline: Instant) -> io::Result<()> {
    loop {
        let mut host = launch_gate::ready(shared, None)?;
        let frozen = Instant::now();
        // Settle known failed exit writes before handing off the remaining PTYs.
        // These commits can also start a child report.
        retry_terminal_exits(&mut host)?;
        host.retry_agent_exits()?;
        // The last byte can reach the PTY before a named input or a child report
        // has recorded its result. Let the original host settle it before handoff.
        if host.typing_for_someone() || launch::checking_out() {
            drop(host);
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "a write is still settling; the current host still owns it",
                ));
            }
            thread::sleep(Duration::from_millis(20));
            continue;
        }
        let mut held = vec![];
        let mut paused = vec![];
        let mut pending = None;
        for (id, terminal) in &host.terminals {
            let live = lock(terminal)?;
            if live.exited {
                continue;
            }
            let Some(pause) = live.input.pause_if_idle()? else {
                pending = Some(live.input.clone());
                break;
            };
            paused.push(pause);
            held.push((id.clone(), live));
        }
        let Some(pending) = pending else {
            let result = hand_over_paused(stream, &mut held, &host, frozen);
            // On failure, resume replies before the read pumps can take the terminal locks.
            drop(paused);
            return result;
        };
        // A write may be waiting for a program to finish printing. Leave the old host
        // and all its terminals free to read and reply while the input drains.
        drop(paused);
        drop(held);
        drop(host);
        pending.wait_until_idle(deadline)?;
    }
}

fn hand_over_paused(
    mut stream: local::Stream,
    held: &mut [(String, std::sync::MutexGuard<'_, Live>)],
    host: &Host,
    frozen: Instant,
) -> io::Result<()> {
    let terminals: Vec<_> = held
        .iter()
        .map(|(id, live)| Handed {
            id: id.clone(),
            pid: live.pid,
            cols: live.cols,
            rows: live.rows,
            title: live.title.clone(),
            cell: live.cell.get(),
            hook_token: host.terminal_tokens.get(id).cloned(),
            wait: host.handoff_wait(id),
        })
        .collect();
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let closing = host
        .closed
        .values()
        .filter(|state| state.armed() && state.request().is_none())
        .map(|state| state.handed.clone())
        .collect();
    send(
        &mut stream,
        CONTROL,
        &Reply::Handoff {
            terminals,
            closing,
            reports: host.report_back.handoff(),
        },
    )?;
    for (id, live) in held.iter_mut() {
        for chunk in live.vt.snapshot()?.chunks(MAX_FRAME - 1) {
            write_frame(&mut stream, SNAPSHOT, chunk)?;
        }
        let reports = live
            .reports
            .handoff(host.recognition.terminal_reports.get(id))?;
        write_frame(&mut stream, READY, &reports)?;
    }
    let masters: Vec<_> = held.iter().map(|(_, live)| &live.master).collect();
    term::send_masters(&stream, &masters)?;
    let count = masters.len();
    // Only a confirmed takeover lets this host go: closing our copies before the new host
    // holds its own would hang up every terminal. Anything else keeps serving.
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    match read_frame(&mut stream) {
        Ok((ACK, taken)) if taken == HANDOFF_TAKEN => {
            let freeze_ms = frozen.elapsed().as_millis();
            log::info!("handed {count} terminals to a newer host; exiting (frozen_ms={freeze_ms})");
            std::process::exit(0);
        }
        other => Err(io::Error::other(format!(
            "handoff not confirmed, still serving ({} ms frozen): {other:?}",
            frozen.elapsed().as_millis()
        ))),
    }
}
/// What a new host answers once it holds every handed-over descriptor.
pub(super) const HANDOFF_TAKEN: &[u8] = b"taken";

/// The host's relay supervisor, taken out of the lock: it calls back into the host.
fn supervisor(shared: &Shared) -> io::Result<std::sync::Arc<super::remote::Supervisor>> {
    lock(shared)?
        .remote
        .clone()
        .ok_or_else(|| io::Error::other(t!("远程还没准备好")))
}

/// Match the desktop's banner against the current overlaid workspace. A delayed
/// claim must not replace the receipt for a newer question on the same desktop.
pub(super) fn current_notification(w: &Workspace, session: &str, key: &str) -> bool {
    w.agent_sessions
        .iter()
        .find(|s| s.id == session)
        .and_then(|s| w.desktop_event(s, fibo_core::content::now()))
        .is_some_and(|(current, state, _)| current == key && state.desktop_enabled(&w.settings))
}

pub(super) fn dispatch(shared: &Shared, request: Request) -> io::Result<Reply> {
    match request {
        Request::MachineId => {
            let socket = supervisor(shared)?.socket();
            Ok(Reply::Text(crate::devices::machine(&socket)?.id))
        }
        Request::RecognitionStatus => Ok(Reply::Recognition(recognition_status(&*lock(shared)?))),
        Request::AgentCommands => {
            // Only the registered executables. Never take a script from the window,
            // or hold the workspace lock while the shell reads the user's profile.
            let names: Vec<_> = fibo_core::agent::Agent::all()
                .into_iter()
                .map(|a| a.executable())
                .collect();
            Ok(Reply::AgentCommands(
                fibo_platform::process::plugin::login_commands(&names),
            ))
        }
        Request::Quotas => {
            // Plugins' files and commands are read outside the lock.
            fibo_core::quota::install();
            let plugins = fibo_core::quota::from_plugins();
            let now = fibo_core::content::now();
            let host = lock(shared)?;
            let all = fibo_core::quota::latest(&host.workspace, &plugins, now);
            Ok(Reply::Quotas(all))
        }
        Request::RefreshAgents => {
            let transcripts = {
                let host = lock(shared)?;
                if let Some(error) = host.store.subscription_error()? {
                    return Err(io::Error::other(error));
                }
                host.transcripts.clone()
            };
            refresh_agents(shared, &super::status::all_transcripts(&transcripts)?)?;
            let mut host = lock(shared)?;
            let waiting: Vec<_> = host
                .workspace
                .agent_sessions
                .iter()
                .map(|s| &**s)
                .filter(|s| s.current)
                .filter(|s| {
                    host.workspace
                        .content
                        .get(&s.id)
                        .is_some_and(|c| c.turn == fibo_core::content::Turn::Waiting)
                })
                .cloned()
                .collect();
            if !waiting.is_empty() {
                host.reconcile(shared, waiting);
            }
            Ok(Reply::Workspace(host.snapshot()))
        }
        request @ Request::Hook { .. } => hook::dispatch(shared, request),
        Request::ClaimNotification {
            session,
            key,
            desktop,
            approval,
        } => {
            let action = {
                let host = lock(shared)?;
                let settings = &host.workspace.settings;
                let receipt = match desktop {
                    Some(id) => serde_json::to_string(&(id, &session)).map_err(io::Error::other)?,
                    None => session.clone(),
                };
                if !(settings.notifications || settings.sound)
                    || !current_notification(&host.snapshot(), &session, &key)
                    || !host.store.claim_notification(&receipt, &key)?
                {
                    return Ok(Reply::NotificationClaimed(false));
                }
                settings.notifications && approval
            };
            let action = action
                .then(|| super::http_ask::notification(shared, &session, &key))
                .flatten();
            Ok(action.unwrap_or(Reply::NotificationClaimed(true)))
        }
        Request::AllowNotification { token } => {
            super::http_ask::allow_notification(shared, &token)?;
            Ok(Reply::Ok)
        }
        request @ Request::PhoneApproval { .. } => {
            super::http_ask::phone::handle(shared, &supervisor(shared)?, request)
        }
        Request::ReloadPlugins => {
            plugins::reload(shared)?;
            Ok(Reply::Ok)
        }
        Request::DiagnosticLogs { bytes } => Ok(Reply::Logs(fibo_core::diagnostic_logs::read(
            supervisor(shared)?.socket().parent(),
            fibo_platform::dirs::logs().as_deref(),
            bytes,
        ))),
        Request::VerboseLog { on } => {
            // Before turning it off, so either way the switch is in the log.
            log::info!("detailed logging {}", if on { "on" } else { "off" });
            fibo_core::verbose_log::apply(on);
            Ok(Reply::Ok)
        }
        Request::Plugins => plugins::installed(),
        Request::ChangePlugin {
            target,
            change,
            force,
        } => plugins::change(shared, &target, change, force),
        Request::InstallPlugin {
            id,
            version,
            package,
            replacing,
            confirmation,
        } => plugins::install(
            shared,
            &id,
            &version,
            &package,
            replacing.as_ref(),
            confirmation.as_deref(),
        ),
        Request::ClientLeft { at } => {
            let mut host = lock(shared)?;
            let mut next = host.workspace.clone();
            next.last_left = at;
            host.commit(next)?;
            Ok(Reply::Ok)
        }
        Request::Workspace => Ok(Reply::Workspace(lock(shared)?.snapshot())),
        Request::SplitRoom {
            target,
            axis,
            share,
        } => {
            let (cols, rows) = split_room(&*lock(shared)?, &target, axis, share)?;
            Ok(Reply::Size { cols, rows })
        }
        Request::Edit { edit, request } => edit::edit(shared, edit, request),
        Request::DecideOutcome {
            edit,
            version,
            request,
        } => edit::decide_outcome(shared, edit, &version, request, None),
        Request::DecideRunOutcome {
            edit,
            version,
            request,
            run,
        } => edit::decide_outcome(shared, edit, &version, request, Some(run)),
        Request::AddFolderSpace { path, request } => edit::add_folder_space(shared, &path, request),
        Request::Once { request, inner } => once::once(shared, request, *inner),
        Request::ConfirmInput { request, inner } => once::confirm_input(shared, &request, &inner),
        request @ (Request::Launch { .. }
        | Request::LaunchTab { .. }
        | Request::RemoteOpen { .. }
        | Request::RemoteOpenWorktree { .. }
        | Request::PassOn(_)
        | Request::LaunchTaskSplit { .. }) => launch::dispatch(shared, request),
        request @ (Request::Chat { .. }
        | Request::ToolCalls { .. }
        | Request::ToolCall { .. }
        | Request::ReadTestOutput { .. }
        | Request::Backfill { .. }) => tool_rows::dispatch(shared, request),
        Request::SearchMessages {
            query,
            sessions,
            before,
        } => {
            let index = { lock(shared)?.index.forker()? };
            let (messages, next) =
                index
                    .open()?
                    .search_messages(&query, &sessions, before.as_ref())?;
            Ok(Reply::MessageMatches { messages, next })
        }
        Request::ReadSearchMessage {
            position,
            generation,
        } => {
            let index = { lock(shared)?.index.forker()? };
            let text = index.open()?.read_search_message(&position, &generation)?;
            Ok(Reply::Text(text))
        }
        Request::TurnChanges { session } => turn_changes::read(shared, &session),
        Request::GitReview { terminal } => revert::git_review::read(shared, terminal),
        Request::Revert(action) => revert::run(shared, action).map(Reply::Revert),
        Request::TurnFile {
            session,
            log,
            path,
            lines,
        } => turn_changes::read_file(shared, &session, log, &path, &lines),
        Request::ReadScreen { id, rows } => {
            let host = lock(shared)?;
            let terminal = host
                .terminals
                .get(&id)
                .ok_or_else(|| io::Error::other("terminal not found"))?;
            let text = lock(terminal)?.vt.tail_text(rows.clamp(1, 10_000))?;
            Ok(Reply::Text(text))
        }
        Request::ReadApproval { id, target } => {
            super::approval::read(shared, &id, &target).map(Reply::Approval)
        }
        Request::InputSuggestion { id } => suggestion::read(shared, &id),
        Request::PrStatus { session } => pr_status::read(shared, &session),
        Request::GitChanges { terminal } => {
            let cwd = {
                let host = lock(shared)?;
                let workspace = &host.workspace;
                let term = workspace
                    .terminals
                    .iter()
                    .find(|term| term.id == terminal)
                    .ok_or_else(|| io::Error::other(t!("终端不存在")))?;
                workspace.terminal_cwd(term)
            };
            crate::git_changes::read(Path::new(&cwd)).map(Reply::GitChanges)
        }
        Request::Modes(ask) => modes::run(shared, ask, None),
        Request::ControlAgent { id, target, action } => {
            agent_control::run(shared, id, target, action)
        }
        Request::AssociateScreen { id } => super::screen_match::associate_pane(shared, &id),
        Request::HandingOver { id, start } => {
            super::launch_probe::handing_over(shared, &id, start).map(|()| Reply::Ok)
        }
        Request::SendText {
            id,
            text,
            submit,
            session,
        } => send_text(shared, &id, &text, submit, session.as_deref()).map(|()| Reply::Ok),
        Request::SendTurn(input) => send_turn(
            shared,
            &input.id,
            &input.text,
            input.steer,
            input.session.as_deref(),
        )
        .map(|()| Reply::Ok),
        Request::SendPictures(input) => pictures::send(shared, &input).map(|()| Reply::Ok),
        Request::ReportToSession {
            child,
            parent,
            parent_session,
        } => {
            let mut host = lock(shared)?;
            for id in [&child, &parent] {
                if !host.terminals.contains_key(id) {
                    return Err(io::Error::other(t!("终端 {id} 不存在", id)));
                }
            }
            if child == parent {
                return Err(io::Error::other(t!("不能让终端向自己汇报")));
            }
            let w = host.snapshot();
            host.report_back
                .link(&w, &child, &parent, &parent_session)?;
            Ok(Reply::Ok)
        }
        Request::AnswerApproval {
            id,
            question,
            allow,
        } => {
            super::approval::answer(
                shared,
                ApprovalAnswer {
                    id,
                    question,
                    allow,
                    ..Default::default()
                },
            )?;
            Ok(Reply::Ok)
        }
        Request::AnswerAlways { id, question } => {
            super::approval::answer(
                shared,
                ApprovalAnswer {
                    id,
                    question,
                    allow: true,
                    always: true,
                    ..Default::default()
                },
            )?;
            Ok(Reply::Ok)
        }
        Request::AnswerInstance { instance, answer } => {
            super::approval::answer_instance(shared, answer, Some(instance))?;
            Ok(Reply::Ok)
        }
        Request::WaitKey {
            id,
            target,
            instance,
            key,
        } => super::wait::press(shared, id, target, instance, key).map(|()| Reply::Ok),
        Request::AnswerQuestion {
            id,
            target,
            instance,
            answer,
        } => super::wait::reply(shared, id, target, instance, answer).map(|()| Reply::Ok),
        Request::AnswerPrompt(answer) => {
            super::approval::answer(shared, answer).map(|()| Reply::Ok)
        }
        Request::AnswerFirst {
            id,
            instance,
            answer,
        } => {
            answer_first(shared, &id, instance, answer)?;
            Ok(Reply::Ok)
        }
        Request::SendKeys { id, keys } => {
            send_keys(shared, &id, &keys)?;
            Ok(Reply::Ok)
        }
        Request::SendInput { id, bytes } => {
            type_input(shared, &id, &bytes)?;
            Ok(Reply::Ok)
        }
        Request::Interrupt { .. } | Request::AwaitInterrupt { .. } => Err(io::Error::other(t!(
            "无法确认原来的 Agent 和轮次，请刷新后再操作"
        ))),
        Request::RemoteConfigure {
            enabled,
            relay,
            key,
            also,
        } => {
            supervisor(shared)?.configure(enabled, relay, key, also)?;
            Ok(Reply::Ok)
        }
        Request::RemotePair { name, role } => {
            let remote = supervisor(shared)?;
            let relay = remote.relay();
            if relay.is_empty() {
                return Err(io::Error::other(t!("先填中继地址")));
            }
            let role = crate::devices::parse_role(&role)?;
            let name = Some(name.trim())
                .filter(|n| !n.is_empty())
                .unwrap_or(t!("手机"));
            let alts: Vec<String> = remote.also().into_iter().map(|a| a.relay).collect();
            let (_, link) = crate::devices::pair_link(&remote.socket(), &relay, &alts, name, role)?;
            remote.refresh();
            Ok(Reply::Text(link))
        }
        Request::RemoteDevice { device, change } => {
            let remote = supervisor(shared)?;
            let socket = remote.socket();
            match change {
                RemoteChange::Role(role) => {
                    crate::devices::set_role(&socket, &device, crate::devices::parse_role(&role)?)?;
                }
                RemoteChange::Kick => {
                    crate::devices::kick(&socket, &device)?;
                }
                RemoteChange::Revoke => {
                    crate::devices::remove(&socket, &device)?;
                }
                RemoteChange::RelayLearned { migration, relay } => {
                    if !remote.relay_learned(&device, &migration, &relay)? {
                        return Ok(Reply::Ok);
                    }
                }
                RemoteChange::Refresh => (),
            }
            remote.refresh();
            Ok(Reply::Ok)
        }
        Request::RemoteReport { worker, live } => {
            supervisor(shared)?.report(worker.as_deref(), live);
            Ok(Reply::Ok)
        }
        Request::SaveImage { data } => {
            crate::pictures::receive_drop(&supervisor(shared)?.socket(), None, data)
        }
        Request::SaveFile { name, data } => {
            crate::pictures::receive_drop(&supervisor(shared)?.socket(), Some(name), data)
        }
        Request::GitBranches { dirs, upstream } => Ok(if upstream.is_empty() {
            Reply::GitBranches(fibo_core::git_head::read_branches(&dirs))
        } else {
            Reply::GitBranchStatus(fibo_core::git_head::read_status(&dirs, &upstream))
        }),
        Request::ListDirs { path, query } => Ok(Reply::Dirs(crate::folders::list(&path, &query)?)),
        Request::MakeDir { path } => {
            let made = crate::folders::make_dir(&path)?;
            Ok(Reply::Text(made.to_string_lossy().into_owned()))
        }
        Request::WorktreeOptions { from } => new_worktree::options(Path::new(&from)),
        Request::NewWorktree { from, name, base } => Ok(Reply::Text(new_worktree::make(
            &from,
            &name,
            base.as_deref(),
        )?)),
        Request::TerminalCwd { id } => {
            let host = lock(shared)?;
            let terminal = host
                .terminals
                .get(&id)
                .ok_or_else(|| io::Error::other("terminal not found"))?;
            let live = lock(terminal)?;
            if live.exited {
                return Err(io::Error::other("terminal has exited"));
            }
            // What the shell reports (OSC 7) is the truth for it; the process directory
            // is the fallback for a shell without the integration.
            if let Some(path) = live.vt.pwd(&hostname()).filter(|p| Path::new(p).is_dir()) {
                return Ok(Reply::Cwd(path));
            }
            let pid = host
                .workspace
                .terminals
                .iter()
                .find(|t| t.id == id)
                .and_then(|t| t.pid)
                .ok_or_else(|| io::Error::other("terminal PID missing"))?;
            // Explicit split action only, querying this managed shell, never polling.
            let path = fibo_platform::inspect::cwd(pid).ok_or_else(io::Error::last_os_error)?;
            Ok(Reply::Cwd(path))
        }
        Request::StopAgent { .. } => Err(io::Error::other(t!(
            "请更新 Fibo 后再停止 Agent，未发送停止信号"
        ))),
        Request::StopRun(run) => agent_run::stop_run(shared, &run),
        Request::RecoverTerminal { id, place } => recover_terminal::run(shared, &id, place),
        Request::Stop { id } => {
            let terminal = launch_gate::ready(shared, Some(&id))?
                .terminals
                .get(&id)
                .cloned()
                .ok_or_else(|| io::Error::other("terminal not found"))?;
            stop_terminal(&terminal)?;
            Ok(Reply::Ok)
        }
        _ => Err(io::Error::other("operation requires an attached terminal")),
    }
}

/// Room for both halves of a split of `target`, at the size it is shown now, and the
/// new pane's size, so it starts close to how it will show. A terminal this host does
/// not run has no size to judge; the edit refuses it.
fn split_room(
    host: &Host,
    target: &str,
    axis: fibo_core::layout::Axis,
    share: u16,
) -> io::Result<(u16, u16)> {
    let Some(terminal) = host.terminals.get(target) else {
        return Err(io::Error::other(t!("终端不存在")));
    };
    let (cols, rows) = {
        let live = lock(terminal)?;
        (live.cols, live.rows)
    };
    fibo_core::layout::Layout::split_room(cols, rows, axis, share).map_err(io::Error::other)
}
