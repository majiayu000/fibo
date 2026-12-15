//! Identity of an observed binding. Neither the session id, the terminal id nor
//! the numeric pid alone survives a delayed command safely.
use super::*;
use fibo_platform::inspect;

pub(super) struct AgentProcess {
    pub session: String,
    pub terminal: String,
    started: Option<u64>,
    token: String,
    input: Option<Arc<std::sync::atomic::AtomicU64>>,
}

impl Host {
    /// Repeated probes keep the token. After a detach, even another observation
    /// of the same pid and same conversation is a different binding.
    pub(super) fn bind_process(&mut self, pid: u32, terminal: &str, session: &str) -> bool {
        let started = inspect::started_micros(pid);
        if self
            .agent_pids
            .get(&pid)
            .is_some_and(|p| p.session == session && p.terminal == terminal && p.started == started)
        {
            return false;
        }
        self.agent_pids.insert(
            pid,
            AgentProcess {
                session: session.into(),
                terminal: terminal.into(),
                started,
                token: uuid::Uuid::new_v4().to_string(),
                input: self
                    .terminals
                    .get(terminal)
                    .and_then(|t| lock(t).ok().map(|live| live.input.input_counter())),
            },
        );
        true
    }

    /// A wrapper plus a CLI may be indistinguishable until one exits. Never
    /// select an arbitrary pid or issue a permit without a known birth time.
    pub(super) fn agent_runs(&self) -> HashMap<String, RunStamp> {
        let mut candidates = HashMap::new();
        for p in self.agent_pids.values() {
            candidates
                .entry(&p.session)
                .and_modify(|target| *target = None)
                .or_insert(p.started.map(|_| p));
        }
        candidates
            .into_iter()
            .filter_map(|(session, process)| {
                let process = process?;
                Some((
                    session.clone(),
                    RunStamp {
                        token: process.token.clone(),
                        input: process
                            .input
                            .as_ref()
                            .map(|counter| counter.load(Ordering::Relaxed)),
                    },
                ))
            })
            .collect()
    }

    /// The one process currently responsible for this terminal, if known.
    pub(super) fn bound_process(&self, terminal: &str) -> Option<(u32, u64, &str)> {
        let s = self.workspace.current_agent(terminal)?;
        let mut procs = self.agent_pids.iter().filter(|(_, p)| p.session == s.id);
        let (&pid, p) = procs.next()?;
        if p.terminal != terminal || procs.next().is_some() {
            return None;
        }
        Some((pid, p.started?, &p.token))
    }

    /// A CLI that is still alive may no longer be receiving this PTY's input.
    pub(super) fn owns_input(&self, id: &str, live: &Live) -> bool {
        use fibo_platform::process;
        !live.exited
            && self.bound_process(id).is_some_and(|(pid, birth, _)| {
                inspect::started_micros(pid) == Some(birth)
                    && (!process::FOREGROUND_GROUPS
                        || live
                            .master
                            .foreground_group()
                            .is_some_and(|g| process::in_group(pid, g)))
            })
    }

    pub(super) fn run_token(&self, terminal: &str) -> Option<&str> {
        self.bound_process(terminal).map(|(_, _, token)| token)
    }

    /// The OS delivers only a pid. An exit queued for its previous owner must
    /// not release a replacement that is still alive with its own command line.
    pub(super) fn observed_exit(&mut self, pid: u32) -> io::Result<()> {
        if let Some(started) = self.agent_pids.get(&pid).and_then(|p| p.started) {
            if inspect::started_micros(pid) == Some(started)
                && fibo_platform::process::exists(pid as i32)
                && inspect::argv(pid).is_ok_and(|args| !args.is_empty())
            {
                return Ok(());
            }
        }
        self.agent_exited(pid)
    }

    /// Check the process birth again after an observation made outside the host lock.
    pub(super) fn live_run(&self, run: &AgentRun) -> Option<(u32, u64)> {
        self.run_process(run)
            .filter(|&(pid, started)| inspect::started_micros(pid) == Some(started))
    }

    pub(super) fn run_process(&self, run: &AgentRun) -> Option<(u32, u64)> {
        if self.workspace.current_agent(&run.terminal)?.id != run.session {
            return None;
        }
        let (pid, started, token) = self.bound_process(&run.terminal)?;
        (run.token == token).then_some((pid, started))
    }
}

/// A program can exec a different executable without changing pid or birth.
/// Check the selected PTY tree off-lock. The caller rechecks the binding when
/// it regains the host lock, before committing a close or sending a signal.
pub(super) fn observe_run(
    host: std::sync::MutexGuard<'_, Host>,
    run: &AgentRun,
) -> io::Result<Option<(u32, u64)>> {
    let Some((pid, started)) = host.run_process(run) else {
        return Ok(None);
    };
    let Some(session) = host.workspace.current_agent(&run.terminal) else {
        return Ok(None);
    };
    let runtime = session.runtime;
    let Some(terminal) = fibo_core::status::live_terminal(&host.workspace, session).cloned() else {
        return Ok(None);
    };
    drop(host);
    let workspace = Workspace {
        terminals: vec![terminal],
        ..Default::default()
    };
    let processes = crate::recognition::processes(&workspace)?;
    let matches = processes
        .iter()
        .any(|p| p.pid == pid && p.runtime == Some(runtime))
        && crate::recognition::terminal_for_process(pid, &processes, &workspace).as_deref()
            == Some(&run.terminal);
    Ok(matches.then_some((pid, started)))
}

pub(super) fn stop_run(shared: &Shared, run: &AgentRun) -> io::Result<Reply> {
    let changed = || io::Error::other(t!("Agent 进程身份已变化，未发送停止信号"));
    let (pid, started) = observe_run(lock(shared)?, run)?.ok_or_else(changed)?;
    let host = lock(shared)?;
    if host.run_process(run) != Some((pid, started))
        || !fibo_platform::process::terminate_if_started(pid, started)?
    {
        return Err(changed());
    }
    Ok(Reply::Ok)
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_exit_restart_or_process_reuse_ends_a_permit_but_a_repeated_probe_does_not() {
        let (mut host, root) = super::super::tests::fixture();
        host.workspace = fibo_core::sample::every_state();
        let session = "review";
        let terminal = "pty-review";
        let pid = std::process::id();
        assert!(host.snapshot().agent_run(terminal).is_none());
        assert!(host.bind_process(pid, terminal, session));
        let run = host.snapshot().agent_run(terminal).unwrap();
        assert!(!host.bind_process(pid, terminal, session));
        host.observed_exit(pid).unwrap();
        assert!(host.run_process(&run).is_some());
        host.bind_process(0, terminal, session);
        assert!(host.snapshot().agent_run(terminal).is_none());
        assert!(host.run_process(&run).is_none());
        host.agent_exited(0).unwrap();
        assert_eq!(host.snapshot().agent_run(terminal), Some(run.clone()));
        host.agent_pids.get_mut(&pid).unwrap().started = Some(0);
        assert!(host
            .review_snapshot(Some(&run))
            .unwrap()
            .agent_run(terminal)
            .is_none());
        assert!(host.bind_process(pid, terminal, session));
        assert!(host.run_process(&run).is_none());
        drop(host);
        std::fs::remove_dir_all(root).unwrap();
    }
}
