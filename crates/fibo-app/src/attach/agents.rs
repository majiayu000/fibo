//! Attached windows share a process, but each host owns its own Agent declarations.
use super::Host;
use fibo_core::agent::{Agent, AgentChoice};
use fibo_core::protocol::{Reply, Request};
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};

impl Host {
    pub fn machine_info(&self) -> Option<fibo_remote::protocol::Machine> {
        let (id, name) = self.machine()?;
        let agent_names = crate::sync::lock(&self.0.as_ref()?.agents)
            .iter()
            .map(|a| (a.agent.key().to_lowercase(), a.name.clone()))
            .collect();
        Some(fibo_remote::protocol::Machine {
            id: if id.is_empty() { self.name() } else { id },
            name: if name.is_empty() { self.name() } else { name },
            agent_names,
        })
    }

    /// A reload can change a template without changing the executable or name.
    pub fn agent_revision(&self) -> u64 {
        self.0
            .as_ref()
            .map_or_else(fibo_core::agent::generation, |f| {
                f.agent_revision.load(Ordering::Acquire)
            })
    }

    pub fn forget_agents(&self) {
        if let Some(f) = &self.0 {
            // A replacement route can reach the very same host instance. Its
            // first probe must not accept the old route's first answer.
            static NEXT: AtomicU64 = AtomicU64::new(1);
            crate::sync::lock(&f.agents).clear();
            f.agent_revision
                .store(NEXT.fetch_add(1, Ordering::Relaxed), Ordering::Release);
        }
    }

    /// Never install a remote declaration in the window's process-wide registry.
    pub fn set_agents(&self, agents: Vec<AgentChoice>) {
        if let Some(f) = &self.0 {
            *crate::sync::lock(&f.agents) = agents;
        }
    }

    pub fn agents(&self) -> Vec<Agent> {
        match &self.0 {
            None => Agent::all(),
            Some(f) => crate::sync::lock(&f.agents)
                .iter()
                .map(|a| a.agent)
                .collect(),
        }
    }

    pub fn has_agent(&self, agent: Agent) -> bool {
        match &self.0 {
            None => agent.spec().is_some(),
            Some(f) => crate::sync::lock(&f.agents)
                .iter()
                .any(|a| a.agent == agent),
        }
    }

    /// A removed declaration still has a stored key. A local declaration with
    /// that key says nothing about the one that was removed.
    pub fn agent_name(&self, agent: Agent) -> String {
        match &self.0 {
            None => agent.name().to_owned(),
            Some(f) => crate::sync::lock(&f.agents)
                .iter()
                .find(|a| a.agent == agent)
                .map_or_else(|| agent.key().to_owned(), |a| a.name.clone()),
        }
    }

    pub fn agent_executable(&self, agent: Agent) -> String {
        match &self.0 {
            None => agent.executable().to_owned(),
            Some(f) => crate::sync::lock(&f.agents)
                .iter()
                .find(|a| a.agent == agent)
                .map_or_else(|| agent.key().to_owned(), |a| a.executable.clone()),
        }
    }

    /// The login shell may turn bracketed paste back on after an Agent exits.
    /// A declared hint must match the machine where this pane actually runs.
    pub fn agent_input_ready(&self, agent: Option<Agent>, tail: &str) -> bool {
        let Some(f) = &self.0 else {
            return agent.map_or_else(
                || fibo_core::agent_input::any_input_ready(tail),
                |a| a.input_ready(tail),
            );
        };
        let choices = crate::sync::lock(&f.agents);
        choices.iter().any(|a| {
            agent.is_none_or(|agent| agent == a.agent)
                && fibo_core::agent_input::input_ready(&a.input_hint, tail)
        })
    }

    pub fn ask_agent(&self, instance: &str, request: &Request) -> io::Result<Reply> {
        let changed = || io::Error::other(t!("后台连接已更换，请重新打开后再试"));
        let f = self.0.as_ref().ok_or_else(changed)?;
        let current = || {
            !f.stopped.load(Ordering::Acquire)
                && crate::sync::lock(&super::FORWARDS)
                    .iter()
                    .any(|live| std::sync::Arc::ptr_eq(live, f))
        };
        if instance.is_empty() || !current() {
            return Err(changed());
        }
        let reply = fibo_core::delivery::attempt_on(&f.local, instance, request)
            .into_result()
            .map_err(agent_error)?;
        if !current() {
            return Err(changed());
        }
        Ok(reply)
    }

    /// Resolve only through the original forward. Its command is for that
    /// terminal or for explicit copying, never a local process or a plugin.
    pub fn agent_command(
        &self,
        instance: &str,
        agent: Agent,
        resume: Option<String>,
    ) -> io::Result<(String, Vec<String>)> {
        match self.ask_agent(instance, &Request::AgentCommand { agent, resume })? {
            Reply::AgentCommand { command, argv } => Ok((command, argv)),
            _ => Err(io::Error::other(t!("后台没有返回 Agent 命令"))),
        }
    }
}

fn agent_error(error: io::Error) -> io::Error {
    if error
        .to_string()
        .starts_with("unsupported or invalid request")
    {
        io::Error::other(t!(
            "后台版本太旧，无法读取 Agent 声明，请更新目标电脑的后台后再试"
        ))
    } else {
        error
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attach::as_far;
    use fibo_core::protocol::{CONTROL, MAJOR, receive, send};
    use fibo_platform::local::Listener;

    #[test]
    fn choices_names_and_input_hints_belong_to_each_forward() {
        let here = Host::default();
        let remote = Agent::from_key("remote-only");
        let choice = |agent: Agent, name: &str| AgentChoice {
            agent,
            name: name.into(),
            executable: "there-cli".into(),
            input_hint: vec!["Ask there".into()],
        };
        let path = std::env::temp_dir().join("agent-choices/workbench.sock");
        let first = as_far(&path, || {
            let host = Host::of(&path);
            assert!(host.agents().is_empty());
            assert!(!host.has_agent(Agent::Codex));
            host.set_agents(vec![choice(remote, "First")]);
            assert_eq!(host.agents(), [remote]);
            assert_eq!(host.agent_executable(remote), "there-cli");
            assert!(host.agent_input_ready(Some(remote), "Ask there"));
            assert!(!host.agent_input_ready(Some(remote), "› Ask Codex to do anything"));
            host
        });
        as_far(&path, || {
            let second = Host::of(&path);
            assert!(second.agents().is_empty());
            second.set_agents(vec![choice(remote, "Second")]);
            assert_eq!(second.agent_name(remote), "Second");
            assert_eq!(first.agent_name(remote), "First");
            assert!(!here.has_agent(remote));
            assert_eq!(here.agent_name(remote), remote.key());
            assert!(first.agent_command("first", remote, None).is_err());
        });
    }

    #[test]
    fn agent_command_never_falls_back_or_queries_a_replacement() {
        let root = std::env::temp_dir().join(format!("fa-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let socket = root.join("workbench.sock");
        let _ = std::fs::remove_file(&socket);
        let listener = Listener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            for instance in ["chosen", "chosen", "replacement"] {
                let mut stream = listener.accept().unwrap();
                let _: Request = receive(&mut stream).unwrap();
                let hello = Reply::Hello {
                    major: MAJOR,
                    instance: instance.into(),
                    build: Default::default(),
                };
                send(&mut stream, CONTROL, &hello).unwrap();
                let request = receive::<Request>(&mut stream);
                if instance == "replacement" {
                    assert!(request.is_err(), "a new host must only see Hello");
                    break;
                }
                let reply = match request.unwrap() {
                    Request::AgentCommand {
                        agent: Agent::Codex,
                        resume: None,
                    } => Reply::AgentCommand {
                        command: "codex --there".into(),
                        argv: vec!["there-shell".into(), "codex --there".into()],
                    },
                    Request::AgentCommand {
                        agent: Agent::Codex,
                        resume: Some(_),
                    } => Reply::Error("unsupported or invalid request: AgentCommand".into()),
                    other => panic!("unexpected request {other:?}"),
                };
                send(&mut stream, CONTROL, &reply).unwrap();
            }
        });
        as_far(&socket, || {
            let host = Host::of(&socket);
            let resolve = |resume| host.agent_command("chosen", Agent::Codex, resume);
            let (line, argv) = resolve(None).unwrap();
            assert_eq!(line, "codex --there");
            assert_eq!(argv, ["there-shell", "codex --there"]);
            let old = resolve(Some("before".into())).unwrap_err();
            assert_eq!(
                old.to_string(),
                t!("后台版本太旧，无法读取 Agent 声明，请更新目标电脑的后台后再试")
            );
            assert_eq!(
                resolve(None).unwrap_err().to_string(),
                t!("后台连接已更换，请重新打开后再试")
            );
        });
        server.join().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
