use super::{Process, PS_SPAWNS};
use fibo_core::model::{Agent, ProcessState, Workspace};
use fibo_platform::inspect;
use std::{
    collections::{HashMap, HashSet},
    io,
};

use std::sync::atomic::Ordering;
/// Claude Code writes no transcript when it believes it is a nested child session, so
/// nothing can ever bind it. Only the variable's presence matters; its value is not kept.
pub fn claude_transcript_off(pid: u32) -> bool {
    inspect::env_var(pid, "CLAUDE_CODE_CHILD_SESSION").is_some()
}
/// The Agent a user names before a wrapper: `FIBO_AGENT`, the name the README teaches,
/// or the older `MOORING_AGENT`. The host reads another process's environment here, so
/// `legacy::adopt_old_env` (which only copies within its own process) does not cover it.
fn agent_hint(pid: u32) -> Option<Agent> {
    agent_hint_in(|name| inspect::env_var(pid, name))
}
pub(super) fn agent_hint_in(env: impl Fn(&str) -> Option<String>) -> Option<Agent> {
    let old = fibo_core::protocol::AGENT_ENV;
    fibo_core::legacy::fibo_name(old)
        .and_then(|brand| env(&brand))
        .or_else(|| env(old))
        .and_then(|v| agent_named(&v))
}
/// The Agent a `FIBO_AGENT` / `MOORING_AGENT` value names, by key or executable, in any case.
pub(super) fn agent_named(value: &str) -> Option<Agent> {
    let value = value.trim();
    Agent::all()
        .into_iter()
        .find(|a| a.key().eq_ignore_ascii_case(value) || a.executable().eq_ignore_ascii_case(value))
}
/// Which hinted processes stand for an Agent: the outermost of each chain (children
/// inherit the variable), and only where no process below is recognized by name, so a
/// wrapper that leaves the real CLI visible is not counted twice.
pub(super) fn hinted_roots(
    raw: &[(u32, u32, Option<Agent>, Option<Agent>)],
) -> HashMap<u32, Agent> {
    let parent: HashMap<u32, u32> = raw.iter().map(|r| (r.0, r.1)).collect();
    let hinted: HashMap<u32, Agent> = raw.iter().filter_map(|r| Some((r.0, r.3?))).collect();
    let named: HashMap<u32, Agent> = raw.iter().filter_map(|r| Some((r.0, r.2?))).collect();
    let below = |root: u32, pid: u32| {
        let mut seen = HashSet::new();
        let mut at = pid;
        while seen.insert(at) {
            match parent.get(&at) {
                Some(p) if *p == root => return true,
                Some(p) => at = *p,
                None => return false,
            }
        }
        false
    };
    hinted
        .iter()
        // A visible CLI has no hint in `raw`, but its commands still inherit the wrapper's hint.
        .filter(|(pid, agent)| {
            !parent
                .get(*pid)
                .is_some_and(|p| hinted.contains_key(p) || named.get(p) == Some(*agent))
        })
        .filter(|(pid, _)| !named.keys().any(|n| below(**pid, *n)))
        .map(|(pid, agent)| (*pid, *agent))
        .collect()
}
/// Enumerate only the trees rooted at live PTYs. No global ps or process-name scan.
pub fn processes(workspace: &Workspace) -> io::Result<Vec<Process>> {
    let roots: Vec<_> = workspace
        .terminals
        .iter()
        .filter(|t| t.state == ProcessState::Running)
        .filter_map(|t| t.pid)
        .collect();
    let below = inspect::descendants(&roots)?;
    let parents: HashMap<_, _> = below.iter().copied().collect();
    let selected: HashSet<_> = roots
        .iter()
        .copied()
        .chain(below.iter().map(|(pid, _)| *pid))
        .collect();
    if selected.is_empty() {
        return Ok(vec![]);
    }
    // Read in-process rather than spawning `/bin/ps` per hook: the walk above already knows
    // each child's parent, and ps reads the same KERN_PROCARGS2 argv for its command.
    let mut selected: Vec<_> = selected.into_iter().collect();
    selected.sort_unstable();
    PS_SPAWNS.fetch_add(1, Ordering::Relaxed);
    let selected = (selected.into_iter())
        .map(|pid| (pid, parents.get(&pid).copied().unwrap_or(0)))
        .collect();
    Ok(described(selected, |pid| {
        inspect::argv(pid).unwrap_or_default()
    }))
}
/// What each (pid, parent) is, from one look at each command line. A command an Agent has just
/// started shows the Agent's own line until it runs its program: not another Agent. Taken for
/// one, it held the conversation beside the Agent for as long as it ran.
pub(super) fn described(
    selected: Vec<(u32, u32)>,
    argv: impl Fn(u32) -> Vec<String>,
) -> Vec<Process> {
    let mut lines: HashMap<u32, Vec<String>> =
        selected.iter().map(|(pid, _)| (*pid, argv(*pid))).collect();
    // pid, parent, the Agent its name shows, the Agent a MOORING_AGENT hint names.
    let mut raw = vec![];
    for (pid, parent) in selected {
        let args = &lines[&pid];
        let started = !args.is_empty() && lines.get(&parent) == Some(args);
        let runtime = crate::agents::from_argv(args).filter(|_| !started);
        let hint = if runtime.is_none() {
            agent_hint(pid)
        } else {
            None
        };
        raw.push((pid, parent, runtime, hint));
    }
    let hinted = hinted_roots(&raw);
    let mut processes = vec![];
    for (pid, parent, runtime, _) in raw {
        let runtime = runtime.or_else(|| hinted.get(&pid).copied());
        let args = lines.remove(&pid).unwrap_or_default();
        let (cli_session_id, no_daemon) = runtime
            .map(|a| crate::agents::adapter(a).process_session(pid, &args))
            .unwrap_or_default();
        let launch = runtime
            .map(|a| crate::agents::adapter(a).launch_flags(&args))
            .unwrap_or_default();
        processes.push(Process {
            pid,
            parent,
            runtime,
            cli_session_id,
            no_daemon,
            launch,
        });
    }
    processes
}
