//! Identity of an observed binding. Neither the session id, the terminal id nor
//! the numeric pid alone survives a delayed command safely.
use super::*;
use fibo_platform::inspect;

pub(super) struct AgentProcess {
    pub session: String,
    pub terminal: String,
    started: Option<u64>,
    token: String,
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
            },
        );
        true
    }

    /// A wrapper plus a CLI may be indistinguishable until one exits. Never
    /// select an arbitrary pid or issue a permit without a known birth time.
    pub(super) fn agent_runs(&self) -> HashMap<String, String> {
        let mut candidates = HashMap::new();
        for p in self.agent_pids.values() {
            candidates
                .entry(&p.session)
                .and_modify(|target| *target = None)
                .or_insert(p.started.map(|_| &p.token));
        }
        candidates
            .into_iter()
            .filter_map(|(session, token)| Some((session.clone(), token?.clone())))
            .collect()
    }

    pub(super) fn run_process(&self, run: &AgentRun) -> Option<(u32, u64)> {
        if self.workspace.current_agent(&run.terminal)?.id != run.session {
            return None;
        }
        let mut group = self
            .agent_pids
            .iter()
            .filter(|(_, p)| p.session == run.session);
        let (&pid, p) = group.next()?;
        if group.next().is_some() || p.terminal != run.terminal || p.token != run.token {
            return None;
        }
        Some((pid, p.started?))
    }
}

pub(super) fn stop_run(shared: &Shared, run: &AgentRun) -> io::Result<Reply> {
    let changed = || io::Error::other(t!("Agent 进程身份已变化，未发送停止信号"));
    let ((pid, started), runtime, workspace) = {
        let host = lock(shared)?;
        let process = host.run_process(run).ok_or_else(changed)?;
        let session = host
            .workspace
            .current_agent(&run.terminal)
            .ok_or_else(changed)?;
        (process, session.runtime, host.workspace.clone())
    };
    // Process enumeration must never block another host request.
    let processes = crate::recognition::processes(&workspace)?;
    if !processes
        .iter()
        .any(|p| p.pid == pid && p.runtime == Some(runtime))
        || crate::recognition::terminal_for_process(pid, &processes, &workspace).as_deref()
            != Some(run.terminal.as_str())
    {
        return Err(changed());
    }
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
