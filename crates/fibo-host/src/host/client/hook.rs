//! Handles the hook request.
use super::*;

mod detached;

pub(super) fn dispatch(shared: &Shared, request: Request) -> io::Result<Reply> {
    match request {
        Request::Hook {
            runtime,
            pid,
            cli_session_id,
            transcript,
            ended,
            event,
            facts,
            terminal,
            token,
            cwd,
        } => {
            let (workspace, index, expected_token) = {
                let host = launch_gate::ready(shared, terminal.as_deref())?;
                let expected = terminal
                    .as_deref()
                    .and_then(|id| host.terminal_tokens.get(id).cloned());
                (host.workspace.clone(), host.index.forker()?, expected)
            };
            let mut index = index.open()?;
            let processes = crate::recognition::processes(&workspace)?;
            // Reject unrelated callers before opening any supplied transcript. When the
            // hook's caller already exited or detached, a running terminal that carries
            // a per-terminal token requires that token instead of trusting an unverified ID.
            let by_pid = crate::recognition::terminal_for_process(pid, &processes, &workspace);
            let running_named = terminal.as_deref().filter(|id| {
                workspace
                    .terminals
                    .iter()
                    .any(|t| &t.id == id && t.state == ProcessState::Running)
            });
            if let (Some(supplied), Some(expected)) = (token.as_deref(), expected_token.as_deref())
            {
                if supplied != expected {
                    return Err(io::Error::other("Hook terminal token invalid"));
                }
            }
            let named = match running_named {
                Some(id) if by_pid.as_deref() == Some(id) => Some(id),
                Some(id) => match expected_token.as_deref() {
                    Some(expected) if token.as_deref() == Some(expected) => Some(id),
                    Some(_) => {
                        return Err(io::Error::other("Hook terminal token missing or invalid"));
                    }
                    // Terminals handed over from an older host have no token recorded.
                    None => Some(id),
                },
                None => None,
            };
            if by_pid.is_none()
                && named.is_none()
                && crate::recognition::outside_terminal(&workspace, runtime, &cli_session_id)
                    .is_none()
            {
                let Some(event) = event.as_deref() else {
                    return Err(io::Error::other(detached::UNMANAGED));
                };
                // Validate and update the index completely outside the global Host lock.
                let (path, mut card) = detached::prepare(
                    &workspace,
                    &index,
                    runtime,
                    &cli_session_id,
                    &transcript,
                    event,
                    &facts,
                )?;
                let mut prev_content = workspace
                    .agent_sessions
                    .iter()
                    .find(|s| {
                        s.runtime == runtime
                            && s.cli_session_id == cli_session_id
                            && s.transcript == path
                    })
                    .and_then(|s| workspace.content.get(&s.id).cloned());
                for attempt in 0..3 {
                    let mut host = lock(shared)?;
                    if attempt < 2 {
                        let now_content = host
                            .workspace
                            .agent_sessions
                            .iter()
                            .find(|s| {
                                s.runtime == runtime
                                    && s.cli_session_id == cli_session_id
                                    && s.transcript == path
                            })
                            .and_then(|s| host.workspace.content.get(&s.id).cloned());
                        let changed = match (&prev_content, &now_content) {
                            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                            (None, None) => false,
                            _ => true,
                        };
                        if changed {
                            prev_content = now_content;
                            drop(host);
                            card = index
                                .card_for(runtime, &cli_session_id, &path)?
                                .ok_or_else(|| {
                                    io::Error::other("Background hook card is no longer indexed")
                                })?;
                            continue;
                        }
                    }
                    let mut next = host.workspace.clone();
                    detached::commit_card(&mut next, runtime, &cli_session_id, &path, card)?;
                    host.commit(next)?;
                    break;
                }
                return Ok(Reply::Ok);
            }
            let path = if transcript.is_empty() {
                let matches = index.paths_for(runtime, &cli_session_id)?;
                if matches.len() != 1 {
                    return Err(io::Error::other(
                        "Hook transcript absent or ambiguous in index",
                    ));
                }
                std::path::PathBuf::from(&matches[0])
            } else {
                fibo_platform::file_watch::normalized(Path::new(&transcript))?
            };
            // Grok reads Claude's settings and runs its hooks as `--agent claude`; such a
            // hook would bind a Grok conversation as Claude and stamp Claude's events on it.
            if let Some(owner) = crate::recognition::transcript_owner(&path, &index.roots)
                .filter(|owner| *owner != runtime)
            {
                return Err(io::Error::other(format!(
                    "Hook for {} names a {} transcript",
                    runtime.name(),
                    owner.name()
                )));
            }
            // A new Claude announces itself before its first prompt creates the transcript:
            // the hook's own identity binds it now, and the index fills it in once written.
            let written = path.exists();
            let observed = if written {
                index
                    .update(runtime, &path, true)?
                    .ok_or_else(|| io::Error::other("transcript has no CLI identity"))?
            } else if !cwd.is_empty() && !transcript.is_empty() {
                crate::recognition::Transcript {
                    runtime,
                    cli_id: cli_session_id.clone(),
                    path: path.to_string_lossy().into_owned(),
                    cwd: cwd.clone(),
                    updated: fibo_core::content::now(),
                }
            } else {
                return Err(io::Error::other("Hook transcript not written yet"));
            };
            let in_place = matches!(
                facts.source.as_deref(),
                Some("clear" | "resume" | "compact")
            );
            // Validate binding and run index hook + card read outside the global Host lock
            // so `Host` lock never waits behind `Index::gate` or SQLite index writes.
            let base = if written {
                lock(shared)?.workspace.clone()
            } else {
                workspace.clone()
            };
            let mut prepared = base.clone();
            crate::recognition::apply_hook(
                &mut prepared,
                runtime,
                pid,
                named,
                &cli_session_id,
                &observed,
                &processes,
                ended,
                in_place,
            )?;
            if let Some(event) = event.filter(|_| written) {
                index.hook(
                    observed.runtime,
                    &observed.cli_id,
                    &observed.path,
                    &event,
                    &facts,
                )?;
            }
            let mut card = index.card_for(observed.runtime, &observed.cli_id, &observed.path)?;
            let mut prev_content = base
                .agent_sessions
                .iter()
                .find(|s| s.runtime == runtime && s.cli_session_id == cli_session_id)
                .and_then(|s| base.content.get(&s.id).cloned());
            let mut host = {
                let mut attempt = 0u8;
                loop {
                    let host = lock(shared)?;
                    if host.workspace.revision != base.revision && attempt < 2 {
                        let now_content = host
                            .workspace
                            .agent_sessions
                            .iter()
                            .find(|s| s.runtime == runtime && s.cli_session_id == cli_session_id)
                            .and_then(|s| host.workspace.content.get(&s.id).cloned());
                        let changed = match (&prev_content, &now_content) {
                            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                            (None, None) => false,
                            _ => true,
                        };
                        if changed {
                            prev_content = now_content;
                            attempt += 1;
                            drop(host);
                            card = index.card_for(
                                observed.runtime,
                                &observed.cli_id,
                                &observed.path,
                            )?;
                            continue;
                        }
                    }
                    break host;
                }
            };
            let mut next = if host.workspace.revision == base.revision {
                prepared
            } else {
                let mut next = host.workspace.clone();
                crate::recognition::apply_hook(
                    &mut next,
                    runtime,
                    pid,
                    named,
                    &cli_session_id,
                    &observed,
                    &processes,
                    ended,
                    in_place,
                )?;
                next
            };
            if let Some(s) = next
                .agent_sessions
                .iter()
                .find(|s| s.runtime == runtime && s.cli_session_id == cli_session_id)
            {
                if let Some(card) = card {
                    next.content.insert(s.id.clone(), std::sync::Arc::new(card));
                }
                if written {
                    host.shell_watch.listed(&s.id, &facts);
                }
            }
            host.commit(next)?;
            let mut ancestor = pid;
            let mut hook_files = HashMap::new();
            while let Some(process) = processes.iter().find(|p| p.pid == ancestor) {
                if process.runtime == Some(runtime) {
                    hook_files.insert(ancestor, vec![observed.path.clone()]);
                    break;
                }
                if ancestor == process.parent {
                    break;
                }
                ancestor = process.parent;
            }
            // A hook run in the background has left its CLI's process tree; the terminal
            // it names then has to hold exactly one such CLI for its exit to be watched.
            if hook_files.is_empty() && !ended {
                let mut runs = processes.iter().filter(|p| {
                    p.runtime == Some(runtime)
                        && !processes
                            .iter()
                            .any(|c| c.parent == p.pid && c.runtime == p.runtime)
                        && named.is_some_and(|named| {
                            crate::recognition::terminal_for_process(p.pid, &processes, &workspace)
                                .as_deref()
                                == Some(named)
                        })
                });
                if let (Some(only), None) = (runs.next(), runs.next()) {
                    hook_files.insert(only.pid, vec![observed.path.clone()]);
                }
            }
            host.observe_processes(&processes, &hook_files)?;
            if let Some(events) = &host.log_events {
                events.file(path);
            }
            // The CLI only needs to know it landed: a snapshot here is megabytes built
            // under the host lock on every hook event, then thrown away.
            Ok(Reply::Ok)
        }
        _ => unreachable!("request routed by client::dispatch"),
    }
}
