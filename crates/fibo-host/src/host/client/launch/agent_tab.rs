//! An Agent started by the host in a new tab, its first message on its command line, as
//! 开始 from the phone does. For a due todo and for a conversation passed on.
use super::*;
use fibo_core::model::{Agent, AgentStart, Tab};

pub(in crate::host) struct AgentTab<'a> {
    pub agent: Agent,
    /// Its first message.
    pub text: &'a str,
    pub space: String,
    pub cwd: String,
    /// The todo the conversation works for.
    pub task: Option<String>,
    /// Refuse when that todo already has a conversation running.
    pub only_one: bool,
    pub terminal: String,
}

impl AgentTab<'_> {
    pub(in crate::host) fn request(self) -> io::Result<Request> {
        let Self {
            agent, terminal, ..
        } = self;
        if agent.spec().is_none() {
            // A declared Agent whose file is gone.
            return Err(io::Error::other(t!("这个 Agent 已经不在了，没有启动")));
        }
        let runtime = fibo_core::plugin_context::runtime().unwrap_or_default();
        let colors = fibo_core::scheme::LaunchColors::for_socket(
            &runtime.join("workbench.sock"),
            &self.space,
        );
        let (argv, first) = crate::agents::launch::launch(
            &fibo_platform::shell::interactive(),
            &agent.key().to_lowercase(),
            agent.command(),
            Some(self.text),
            &[],
            false,
        )?;
        Ok(Request::LaunchTab {
            launch: Box::new(Request::Launch {
                id: terminal.clone(),
                space: self.space.clone(),
                argv,
                cwd: self.cwd,
                cols: 100,
                rows: 30,
                scheme: colors.base(),
                colors: Some(colors),
                start: Some(AgentStart::new(agent, first)),
            }),
            task_to_start: self.task.clone().filter(|_| self.only_one),
            tab: Tab {
                id: format!("tab-{terminal}"),
                space: self.space,
                default_task: self.task,
                title: String::new(),
                layout: Some(fibo_core::layout::Layout::Leaf(terminal)),
            },
        })
    }
}
