//! The phone's `diff`: a worktree diff with recent checks for the full role.
//! Git uses the worktree's configuration, and the full role already has shell access.
//! Lesser roles get `diff_summary` from the conversation's log.
use fibo_core::model::Workspace;
use fibo_remote::protocol as rp;
use serde_json::{json, Value};
use std::io;
use std::path::{Path, PathBuf};

/// Room in a line for what wraps the reply (`{"id":…,"ok":…}`).
const LINE_MARGIN: usize = 64;

pub(super) fn diff(socket: &Path, request: &Value, role: super::Role) -> io::Result<Value> {
    if !role.allows("dirs") {
        return super::diff_summary::diff(socket, request);
    }
    let (cwd, checks) = match (request["cwd"].as_str(), request["terminal"].as_str()) {
        (Some(cwd), _) => (super::dirs::expand(cwd)?, Vec::new()),
        (None, Some(t)) => {
            let w = super::held::workspace(socket)?;
            let term = (w.terminals.iter().find(|x| x.id == t))
                .ok_or_else(|| io::Error::other(t!("终端不存在")))?;
            (PathBuf::from(w.terminal_cwd(term)), checks(&w, t))
        }
        (None, None) => return Err(io::Error::other(t!("diff 需要 terminal 或 cwd"))),
    };
    let mut diff = fibo_host::git_changes::read(&cwd)?
        .ok_or_else(|| io::Error::other(t!("这里不是 git 仓库")))?;
    diff.checks = checks;
    fit(&mut diff);
    Ok(json!(diff))
}

/// A reply is one protocol line, and a patch full of quotes and control characters grows
/// when it becomes JSON: patches go, last first, until it fits. Counts all stay.
fn fit(diff: &mut rp::Diff) {
    let mut len = json!(diff).to_string().len();
    for f in diff.files.iter_mut().rev() {
        if len <= rp::MAX_LINE - LINE_MARGIN {
            return;
        }
        if !f.patch.is_empty() {
            len -= json!(f.patch).to_string().len() - 2;
            f.patch.clear();
            f.truncated = true;
            diff.truncated = true;
        }
    }
}

/// How many commands the phone's summary names.
const CHECKS: usize = 3;

/// What the conversation in this terminal last tested, newest first, one per command: the
/// records the log made of its exit codes (`Evidence`), never what the Agent said of them.
pub(super) fn checks(w: &Workspace, terminal: &str) -> Vec<rp::Check> {
    let Some(content) = w.current_agent(terminal).and_then(|s| w.content.get(&s.id)) else {
        return Vec::new();
    };
    let edited = content.files.iter().map(|t| t.at).max().unwrap_or(0);
    let mut out: Vec<rp::Check> = Vec::new();
    for e in content.evidence.iter().rev().filter(|e| e.kind == "test") {
        // `command：counts`, or `command（exit 0，未捕获计数）`.
        let (command, counts) = match e.summary.split_once('：') {
            Some((command, counts)) => (command, counts),
            None => (e.summary.split('（').next().unwrap_or_default(), ""),
        };
        if out.len() == CHECKS {
            break;
        }
        if !out.iter().any(|c| c.command == command) {
            out.push(rp::Check {
                command: command.to_owned(),
                counts: counts.to_owned(),
                ok: e.proves(),
                at: e.at,
                stale: e.at < edited,
            });
        }
    }
    out
}
