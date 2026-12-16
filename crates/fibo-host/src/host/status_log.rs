//! The host log's history of states (docs/decisions/2026-12-16-logging.md §6): one info line
//! when a session in a terminal changes state, naming the rule `status::why` took and the
//! signal that last moved its turn; one when a terminal starts, ends or shows another
//! conversation. `fibo explain` answers for now; these lines answer for three hours ago.
//!
//! Ids, states, rule names and signal names only. A log record, a session title or the
//! screen's lines never go in: the signal's detail is kept only where it names a rule or an
//! event, not where it quotes the log.
use fibo_core::content::Content;
use fibo_core::model::{ProcessState, Workspace};
use fibo_core::status::{self, Status};
use std::collections::HashMap;

/// What the last commit showed. Starts empty, so a host's first commit says where everything
/// stands, under the new pid.
#[derive(Default)]
pub(super) struct StatusLog {
    /// Session current in a terminal -> its state.
    states: HashMap<String, Status>,
    /// Running terminal -> the session current in it, `""` for none.
    terminals: HashMap<String, String>,
}

impl StatusLog {
    /// Writes what changed since the last look at `w`, the snapshot clients see: a prompt
    /// read off the screen is only there, not in the committed workspace.
    pub(super) fn record(&mut self, w: &Workspace) {
        for line in self.changes(w, fibo_core::content::now()) {
            log::info!("{line}");
        }
    }

    pub(super) fn changes(&mut self, w: &Workspace, now: u64) -> Vec<String> {
        let mut out = vec![];
        // One pass over the sessions: a workspace keeps thousands, a handful are current.
        let mut shown: HashMap<&str, &str> = HashMap::new();
        let mut states = HashMap::new();
        for s in w.agent_sessions.iter().filter(|s| s.current) {
            let Some(terminal) = s.terminal.as_deref() else {
                continue;
            };
            shown.insert(terminal, &s.id);
            let (state, rule) = status::why(w, s, now);
            if self.states.get(&s.id) != Some(&state) {
                let before = self
                    .states
                    .get(&s.id)
                    .map_or("-".to_owned(), |b| format!("{b:?}"));
                out.push(format!(
                    "session {} ({}) in {terminal}: {before} -> {state:?}; rule: {rule}{}",
                    s.id,
                    s.runtime.name(),
                    signal(w.content.get(&s.id).map(AsRef::as_ref)),
                ));
            }
            states.insert(s.id.clone(), state);
        }
        let mut terminals = HashMap::new();
        for t in w
            .terminals
            .iter()
            .filter(|t| t.state == ProcessState::Running)
        {
            let now_shows = shown.get(t.id.as_str()).copied().unwrap_or_default();
            match self.terminals.get(&t.id) {
                None => out.push(format!(
                    "terminal {} running, shows {}",
                    t.id,
                    or_none(now_shows)
                )),
                Some(was) if was != now_shows => out.push(format!(
                    "terminal {} shows {} (was {})",
                    t.id,
                    or_none(now_shows),
                    or_none(was)
                )),
                _ => (),
            }
            terminals.insert(t.id.clone(), now_shows.to_owned());
        }
        let mut ended: Vec<_> = self
            .terminals
            .keys()
            .filter(|id| !terminals.contains_key(*id))
            .collect();
        ended.sort();
        for id in ended {
            let how = w.terminals.iter().find(|t| &t.id == id).map_or_else(
                || "row gone".to_owned(),
                |t| format!("{:?}, exit code {:?}", t.state, t.exit_code),
            );
            out.push(format!("terminal {id} ended: {how}"));
        }
        self.states = states;
        self.terminals = terminals;
        out
    }
}

fn or_none(id: &str) -> &str {
    if id.is_empty() {
        "no session"
    } else {
        id
    }
}

/// `; turn set by Hook at 1765870000 (事件：Stop)`. A log record's detail quotes the
/// conversation and a notification's text may, so for 日志 only the name is kept and for
/// Hook only the event.
fn signal(c: Option<&Content>) -> String {
    let Some(c) = c.filter(|c| !c.signal.is_empty()) else {
        return String::new();
    };
    let mut detail = c.signal_detail.lines().next().unwrap_or_default().trim();
    // `事件：Notification（…）`: the event, not what it said.
    if c.signal == "Hook" {
        detail = detail.split('（').next().unwrap_or_default();
    }
    if c.signal == "日志" || detail.is_empty() {
        format!("; turn set by {} at {}", c.signal, c.signal_at)
    } else {
        format!("; turn set by {} at {} ({detail})", c.signal, c.signal_at)
    }
}

#[cfg(test)]
#[path = "status_log_tests.rs"]
mod tests;
