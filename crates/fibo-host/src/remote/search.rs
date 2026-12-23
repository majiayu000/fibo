//! `search`: words in the messages this machine has saved, for the phone's search page. The
//! same query the window's ⌘P asks (`Request::SearchMessages`), over fewer conversations: a
//! space put aside stays off phones, as in `list`.
use super::text;
use fibo_core::{model::*, protocol::*, redact::redact, status, status_group};
use fibo_remote::protocol as rp;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io;
use std::path::Path;

const LIMIT: u64 = 20;
const MOST: u64 = 50;

pub(super) fn search(socket: &Path, request: &Value) -> io::Result<Value> {
    let query = text(request, "query")?.trim();
    if query.chars().count() > rp::LONGEST_QUERY {
        return Err(io::Error::other(t!("要搜的字太长了")));
    }
    // A cursor that cannot be read must not silently give the first page again.
    let before: Option<MessagePosition> = (request["before"].as_str())
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| io::Error::other(t!("这一页已经失效，请重新搜")))?;
    let limit = request["limit"].as_u64().unwrap_or(LIMIT).clamp(1, MOST) as usize;
    let w = super::held::workspace(socket)?;
    let sessions = searchable(&w);
    let ask = Request::SearchMessages {
        query: query.to_owned(),
        sessions: sessions.keys().map(|id| (*id).to_owned()).collect(),
        before,
        redacted: true,
    };
    let Reply::MessageMatches { messages, next } = rpc(socket, &ask)? else {
        return Err(io::Error::other("unexpected reply"));
    };
    let found = page(&w, &sessions, messages, next, limit);
    Ok(json!(found))
}

/// The conversations the window's search covers, less those in a space put aside.
fn searchable(w: &Workspace) -> HashMap<&str, &AgentSession> {
    (w.agent_sessions.iter())
        .map(|s| &**s)
        .filter(|s| status_group::shown(w, s) && !w.session_quiet(s))
        .map(|s| (s.id.as_str(), s))
        .collect()
}

/// The host pages by its own size; a cursor is a place in the order, so a shorter page's is
/// its last message.
fn page(
    w: &Workspace,
    sessions: &HashMap<&str, &AgentSession>,
    mut messages: Vec<MessageMatch>,
    next: Option<MessagePosition>,
    limit: usize,
) -> rp::Found {
    let next = if messages.len() > limit {
        messages.truncate(limit);
        messages.last().map(|m| m.position.clone())
    } else {
        next
    };
    rp::Found {
        matches: (messages.into_iter())
            .filter_map(|m| Some(hit(w, sessions.get(m.position.session.as_str())?, &m)))
            .collect(),
        next: next.map(|p| json!(p).to_string()),
    }
}

fn hit(w: &Workspace, s: &AgentSession, m: &MessageMatch) -> rp::Match {
    rp::Match {
        session: s.id.clone(),
        title: w.session_title(s),
        terminal: status::live_terminal(w, s).map(|t| t.id.clone()),
        space: w.session_space(s).unwrap_or_default().to_owned(),
        cwd: s.cwd.clone(),
        agent: crate::control::agent_label(s.runtime),
        agent_name: s.runtime.name().to_owned(),
        at: m.position.at.max(0) as u64,
        role: if m.user {
            rp::Speaker::User
        } else {
            rp::Speaker::Agent
        },
        // Again here: a host from before `redacted` sends the passage as it is saved.
        text: redact(&m.text).into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(session: &str, at: i64, text: &str) -> MessageMatch {
        MessageMatch {
            position: MessagePosition {
                at,
                session: session.into(),
                inode: 1,
                offset: at,
                ordinal: 0,
            },
            generation: String::new(),
            user: false,
            text: text.into(),
        }
    }

    #[test]
    fn automation_and_a_space_put_aside_are_not_searched() {
        let mut w = fibo_core::sample::every_state();
        w.spaces.push(Space {
            id: "other".into(),
            name: "other".into(),
            cwd: "/other".into(),
        });
        let id = searchable(&w).keys().next().unwrap().to_string();
        let c = std::sync::Arc::make_mut(w.content.get_mut(&id).unwrap());
        c.hidden_reason = "automation".into();
        assert!(!searchable(&w).contains_key(id.as_str()) && !searchable(&w).is_empty());
        w.edit(Edit::SetSpaceQuiet {
            id: "space".into(),
            quiet: true,
        })
        .unwrap();
        assert!(searchable(&w).is_empty());
    }

    #[test]
    fn a_page_is_cut_to_the_limit_and_the_next_starts_after_its_last() {
        let w = fibo_core::sample::every_state();
        let sessions = searchable(&w);
        let id = sessions.keys().next().unwrap().to_string();
        let all = || (1..=3).rev().map(|at| found(&id, at, "x")).collect();
        let first = page(&w, &sessions, all(), None, 2);
        assert_eq!(first.matches.len(), 2);
        let next: MessagePosition = serde_json::from_str(&first.next.unwrap()).unwrap();
        assert_eq!(next.at, 2);
        assert_eq!(page(&w, &sessions, all(), None, 3).next, None);
        // Full as the host gave it: the host's own cursor.
        let more = page(&w, &sessions, all(), Some(next.clone()), 3).next;
        assert_eq!(more, Some(json!(next).to_string()));
    }

    #[test]
    fn a_match_hides_secrets_and_names_a_terminal_only_while_it_runs() {
        let mut w = fibo_core::sample::every_state();
        let s = (w.agent_sessions.iter())
            .find(|s| status::live_terminal(&w, s).is_some())
            .unwrap()
            .clone();
        let m = found(&s.id, 1, "token ghp_0123456789abcdefghijABCDEFGHIJ end");
        let live = hit(&w, &s, &m);
        assert_eq!(live.terminal, s.terminal);
        assert!(!live.text.contains("ghp_") && live.text.ends_with(" end"));
        for t in &mut w.terminals {
            t.state = ProcessState::Exited;
        }
        assert_eq!(hit(&w, &s, &m).terminal, None);
    }
}
