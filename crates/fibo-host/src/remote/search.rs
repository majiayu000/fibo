//! `search`: words in the messages this machine has saved, for the phone's search page. The
//! same query the window's ⌘P asks (`Request::SearchMessages`), over fewer conversations: a
//! space put aside stays off phones, as in `list`.
use super::text;
use fibo_core::{
    model::*, protocol::*, redact::redact, status, status_group, text_search::match_ranges,
};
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
    let space_name = if request["space_name"].is_null() {
        None
    } else {
        Some(text(request, "space_name")?)
    };
    // A cursor that cannot be read must not silently give the first page again.
    let before: Option<MessagePosition> = (request["before"].as_str())
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| io::Error::other(t!("这一页已经失效，请重新搜")))?;
    let limit = request["limit"].as_u64().unwrap_or(LIMIT).clamp(1, MOST) as usize;
    let w = super::held::workspace(socket)?;
    let sessions = searchable(&w, space_name);
    let ask = Request::SearchMessages {
        query: query.to_owned(),
        sessions: sessions.keys().map(|id| (*id).to_owned()).collect(),
        before,
        redacted: true,
    };
    let Reply::MessageMatches { messages, next } = rpc(socket, &ask)? else {
        return Err(io::Error::other("unexpected reply"));
    };
    let found = page(&w, &sessions, messages, next, limit, query);
    Ok(json!(found))
}

/// Narrow the same visible conversations before the host sorts and pages them. The phone's
/// chip groups equal names across machines and includes history beyond the cards in 'list'.
fn searchable<'a>(
    w: &'a Workspace,
    space_name: Option<&str>,
) -> HashMap<&'a str, &'a AgentSession> {
    let visible = (w.agent_sessions.iter())
        .map(|s| &**s)
        .filter(|s| status_group::shown(w, s) && !w.session_quiet(s))
        .map(|s| (s.id.as_str(), s));
    let Some(name) = space_name else {
        return visible.collect();
    };
    let names: HashMap<_, _> = fibo_core::remote_cards::spaces(w)
        .0
        .into_iter()
        .filter(|p| !p.name.is_empty())
        .map(|p| (p.id, p.name))
        .collect();
    visible
        .filter(|(_, s)| {
            let id = w.session_space(s).unwrap_or_default();
            let label = names
                .get(id)
                .map(String::as_str)
                .unwrap_or_else(|| unnamed_space(&s.cwd, id));
            label == name
        })
        .collect()
}

/// As in mobile/src/ui/status.ts (spaceName and base): the last folder, then the space id.
/// A backslash can be part of a POSIX folder name. Keep Windows drive roots intact.
fn unnamed_space<'a>(cwd: &'a str, id: &'a str) -> &'a str {
    if cwd.is_empty() {
        return id;
    }
    let path = cwd.strip_prefix(r"\\?\").unwrap_or(cwd);
    let drive =
        matches!(path.as_bytes(), [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic());
    if drive && path.trim_end_matches('\\').len() == 2 {
        return cwd;
    }
    let windows = drive || cwd.starts_with(r"\\");
    cwd.rsplit(|c| c == '/' || windows && c == '\\')
        .find(|part| !part.is_empty())
        .unwrap_or(cwd)
}

/// The host pages by its own size; a cursor is a place in the order, so a shorter page's is
/// its last message.
fn page(
    w: &Workspace,
    sessions: &HashMap<&str, &AgentSession>,
    mut messages: Vec<MessageMatch>,
    next: Option<MessagePosition>,
    limit: usize,
    query: &str,
) -> rp::Found {
    let next = if messages.len() > limit {
        messages.truncate(limit);
        messages.last().map(|m| m.position.clone())
    } else {
        next
    };
    rp::Found {
        matches: (messages.into_iter())
            .filter_map(|m| {
                let session = sessions.get(m.position.session.as_str())?;
                Some(hit(w, session, &m, query))
            })
            .collect(),
        next: next.map(|p| json!(p).to_string()),
    }
}

/// The core returns UTF-8 byte ranges in order. Walk each stretch once for the phone's String.slice.
fn highlights(text: &str, query: &str) -> Vec<[usize; 2]> {
    let (mut byte, mut units) = (0, 0);
    let mut offset = |end: usize| {
        units += text[byte..end].encode_utf16().count();
        byte = end;
        units
    };
    // Adjacent matches need only one pair on the wire and one styled span.
    match_ranges(text, query)
        .chunk_by(|a, b| a.end == b.start)
        .map(|run| [offset(run[0].start), offset(run[run.len() - 1].end)])
        .collect()
}

fn hit(w: &Workspace, s: &AgentSession, m: &MessageMatch, query: &str) -> rp::Match {
    // Again here: a host from before `redacted` sends the passage as it is saved.
    let text = redact(&m.text).into_owned();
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
        highlights: highlights(&text, query),
        text,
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
        let c = std::sync::Arc::make_mut(w.content.get_mut("running").unwrap());
        c.hidden_reason = "automation".into();
        let name = w.spaces[0].name.as_str();
        for scope in [None, Some(name)] {
            let visible = searchable(&w, scope);
            assert!(!visible.contains_key("running") && !visible.is_empty());
        }
        w.edit(Edit::SetSpaceQuiet {
            id: "space".into(),
            quiet: true,
        })
        .unwrap();
        assert!(searchable(&w, None).is_empty());
        assert!(searchable(&w, Some("project")).is_empty());
    }

    #[test]
    fn the_chip_includes_history_and_every_space_with_its_name_before_paging() {
        let mut w = fibo_core::sample::every_state();
        w.spaces[0].name = "elsewhere".into();
        for (id, cwd, name) in [
            ("closed", "/one", "sys"),
            ("review", "/two", "sys"),
            ("exited", "/old/sys", ""),
        ] {
            w.spaces.push(Space {
                id: id.into(),
                name: name.into(),
                cwd: cwd.into(),
            });
            let s = w.agent_sessions.iter_mut().find(|s| s.id == id).unwrap();
            s.terminal = None;
            s.current = false;
            s.cwd = cwd.into();
        }
        let scoped = searchable(&w, Some("sys"));
        assert_eq!(scoped.len(), 3);
        assert!(["closed", "review", "exited"]
            .iter()
            .all(|id| scoped.contains_key(id)));
        assert!(searchable(&w, Some("SYS")).is_empty());
        assert!(searchable(&w, Some("project")).is_empty());
        assert!(searchable(&w, None).contains_key("running"));
    }

    #[test]
    fn unnamed_spaces_use_the_phones_folder_label() {
        for (cwd, expected) in [
            ("/tmp/A\\B", "A\\B"),
            (r"C:\dev\Fibo", "Fibo"),
            (r"\\home\share\Fibo\", "Fibo"),
            (r"d:/work\Fibo", "Fibo"),
            (r"\\?\D:\src\Fibo", "Fibo"),
            (r"C:\", r"C:\"),
            (r"\\?\D:\", r"\\?\D:\"),
            ("/", "/"),
            ("", "id"),
        ] {
            assert_eq!(unnamed_space(cwd, "id"), expected);
        }
    }

    #[test]
    fn a_page_is_cut_to_the_limit_and_the_next_starts_after_its_last() {
        let w = fibo_core::sample::every_state();
        let sessions = searchable(&w, None);
        let id = sessions.keys().next().unwrap().to_string();
        let all = || (1..=3).rev().map(|at| found(&id, at, "x")).collect();
        let first = page(&w, &sessions, all(), None, 2, "x");
        assert_eq!(first.matches.len(), 2);
        let next: MessagePosition = serde_json::from_str(&first.next.unwrap()).unwrap();
        assert_eq!(next.at, 2);
        assert_eq!(page(&w, &sessions, all(), None, 3, "x").next, None);
        // Full as the host gave it: the host's own cursor.
        let more = page(&w, &sessions, all(), Some(next.clone()), 3, "x").next;
        assert_eq!(more, Some(json!(next).to_string()));
    }

    #[test]
    fn adjacent_matches_share_one_highlight_but_leave_the_gap_alone() {
        assert_eq!(highlights("𠮷🙂🙂 / 🙂", "🙂"), [[2, 6], [9, 11]]);
    }

    #[test]
    fn a_match_hides_secrets_and_names_a_terminal_only_while_it_runs() {
        let mut w = fibo_core::sample::every_state();
        let s = (w.agent_sessions.iter())
            .find(|s| status::live_terminal(&w, s).is_some())
            .unwrap()
            .clone();
        let m = found(&s.id, 1, "token ghp_0123456789abcdefghijABCDEFGHIJ end");
        let live = hit(&w, &s, &m, "end");
        assert_eq!(live.terminal, s.terminal);
        assert!(!live.text.contains("ghp_") && live.text.ends_with(" end"));
        let end = live.text.encode_utf16().count();
        assert_eq!(live.highlights, [[end - 3, end]]);
        assert!(hit(&w, &s, &m, "ghp_").highlights.is_empty());
        for t in &mut w.terminals {
            t.state = ProcessState::Exited;
        }
        assert_eq!(hit(&w, &s, &m, "end").terminal, None);
    }
}
