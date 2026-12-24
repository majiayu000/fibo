//! `agents`: which Agents a new task can start here, for the phone's picker: every one this
//! machine knows, whether its command is installed, and what starting it takes. The answer
//! runs the login shell once, so it goes beside the ordered requests (`guard::is_bg_op`).
use fibo_core::{agent::Agent, protocol::*};
use fibo_remote::protocol as rp;
use serde_json::{json, Value};
use std::io;
use std::path::Path;

pub(super) fn agents(socket: &Path) -> io::Result<Value> {
    // A plugin may have declared or dropped one since this process last looked.
    super::held::recognition(socket)?;
    let default = super::held::workspace(socket)?.settings.default_agent;
    // A host from before the query, or a shell it cannot ask: unknown, never "missing".
    let found = match rpc(socket, &Request::AgentCommands) {
        Ok(Reply::AgentCommands(found)) => found,
        _ => None,
    };
    Ok(json!(rp::AgentChoices {
        default: crate::control::agent_label(default),
        agents: Agent::all()
            .into_iter()
            .map(|a| choice(a, found.as_deref()))
            .collect(),
    }))
}

fn choice(agent: Agent, found: Option<&[String]>) -> rp::AgentChoice {
    let id = crate::control::agent_label(agent);
    let takes = fibo_host::agent_takes(&id);
    let models = fibo_host::agent_models(&id);
    rp::AgentChoice {
        installed: found.map(|names| names.iter().any(|n| n == agent.executable())),
        name: agent.name().to_owned(),
        message: takes.message,
        images: takes.images,
        // A declaration that says nowhere to read conversations has none to go back to.
        last: (agent.spec())
            .is_some_and(|s| s.file.is_none() || s.transcripts.is_some() || s.source.is_some()),
        last_message: takes.message_resuming,
        models: (models.list.into_iter())
            .map(|m| rp::ModelChoice {
                key: m.key,
                label: m.label,
                detail: m.detail,
                efforts: m.efforts,
                older: m.older,
            })
            .collect(),
        default_model: models.default,
        id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_that_cannot_be_asked_leaves_installed_unknown() {
        assert_eq!(choice(Agent::Gemini, None).installed, None);
        let found = ["gemini".to_owned()];
        assert_eq!(choice(Agent::Gemini, Some(&found)).installed, Some(true));
        assert_eq!(choice(Agent::Grok, Some(&found)).installed, Some(false));
    }

    #[test]
    fn each_agent_says_only_what_launch_accepts() {
        for agent in Agent::all() {
            let c = choice(agent, None);
            let start = |words: Option<&str>, pictures: &[String], resuming| {
                fibo_host::agent_launch("sh", &c.id, agent.command(), words, pictures, resuming)
                    .is_ok()
            };
            assert_eq!(start(Some("hi"), &[], false), c.message, "{}", c.id);
            assert_eq!(start(Some("hi"), &[], true), c.last_message, "{}", c.id);
            assert_eq!(start(None, &["/p.png".into()], false), c.images, "{}", c.id);
        }
    }
}
