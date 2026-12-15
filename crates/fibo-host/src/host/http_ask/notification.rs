//! An approval notification can answer its original CLI request by ID, without sending keys.
use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Action {
    token: String,
    pid: u32,
    endpoint: cli_http::Endpoint,
    path: String,
    state: State,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Offered,
    Used,
    Answered,
}

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    target: ControlTarget,
    sessions: Vec<String>,
    pid: u32,
}

fn scope(host: &Host, terminal: &str) -> Option<(&'static Answers, Scope)> {
    let (api, pid, owner) = host.answers_of(terminal)?;
    if !host.workspace.settings.notifications
        || !owner.managed()
        || owner.cli_session_id.is_empty()
        || !host.terminals.contains_key(terminal)
        || !host
            .screen_waits
            .get(terminal)
            .is_some_and(|screen| screen.blocks_chat_input())
    {
        return None;
    }
    Some((
        api,
        Scope {
            target: host.approval_target(terminal)?,
            sessions: host.approval_sessions(owner).map(str::to_owned).collect(),
            pid: pid?,
        },
    ))
}

fn still_here(host: &Host, terminal: &str, api: &Answers, original: &Scope) -> bool {
    scope(host, terminal).is_some_and(|(current_api, current)| {
        std::ptr::eq(api, current_api) && current == *original
    })
}

impl ScopedAsk {
    pub(super) fn used_notification(&self) -> bool {
        self.notification
            .as_ref()
            .is_some_and(|action| action.state != State::Offered)
    }

    pub(super) fn answered_notification(&self) -> bool {
        self.notification
            .as_ref()
            .is_some_and(|action| action.state == State::Answered)
    }

    pub(super) fn answered_endpoint(&self, pid: u32) -> Option<cli_http::Endpoint> {
        self.notification
            .as_ref()
            .filter(|action| action.state == State::Answered && action.pid == pid)
            .map(|action| action.endpoint.clone())
    }

    fn notification(&self, token: &str, scope: &Scope) -> Option<&Action> {
        self.notification.as_ref().filter(|action| {
            action.state == State::Offered
                && action.token == token
                && action.pid == scope.pid
                && self.target == scope.target
                && self.sessions == scope.sessions
        })
    }

    fn use_notification(&mut self, token: &str, scope: &Scope, asked: &Asked) -> bool {
        if self.ask != *asked || self.notification(token, scope).is_none() {
            return false;
        }
        if let Some(action) = self.notification.as_mut() {
            action.state = State::Used;
        }
        true
    }
}

/// Fetch the details on the claim itself. The initial screen event can precede the
/// host's normal async API observation, and a desktop snapshot cannot authorize a later ask.
pub(in crate::host) fn notification(shared: &Shared, session: &str) -> Option<Reply> {
    let (terminal, api, original) = {
        let host = lock(shared).ok()?;
        let terminal = host
            .workspace
            .agent_sessions
            .iter()
            .find(|s| s.id == session)?
            .terminal
            .clone()?;
        let (api, original) = scope(&host, &terminal)?;
        if original.target.session != session {
            return None;
        }
        (terminal, api, original)
    };
    let at = cli_http::notification_endpoint(api, original.pid)?;
    let asked = cli_http::pending_approval(api, &at, &original.sessions).ok()??;
    // A subagent's prompt needs the context presented by the window.
    if original.sessions.first()? != &asked.session {
        return None;
    }
    let path = cli_http::notice_target(&at, &asked)?;
    let subject = t!("读取文件：{path}", path);
    let mut host = lock(shared).ok()?;
    if !still_here(&host, &terminal, api, &original) {
        return None;
    }
    let token = uuid::Uuid::new_v4().simple().to_string();
    let pid = original.pid;
    let mut entry = ScopedAsk::new(original.target, original.sessions, asked);
    if host.http_asks.get(&terminal).is_some_and(|current| {
        current.same_instance(&entry)
            && current
                .notification
                .as_ref()
                .is_some_and(|action| action.pid == pid)
    }) {
        return None;
    }
    entry.next_notification = host
        .http_asks
        .get(&terminal)
        .filter(|current| current.same_request(&entry))
        .and_then(|current| current.next_notification.clone());
    entry.notification = Some(Action {
        token: token.clone(),
        pid,
        endpoint: at,
        path,
        state: State::Offered,
    });
    host.http_asks.insert(terminal, entry);
    Some(Reply::ApprovalNotification { token, subject })
}

pub(in crate::host) fn allow_notification(shared: &Shared, token: &str) -> io::Result<()> {
    let (terminal, original, api, expected, path, endpoint) = {
        let host = lock(shared)?;
        let (terminal, entry) = host
            .http_asks
            .iter()
            .find(|(_, entry)| {
                entry
                    .notification
                    .as_ref()
                    .is_some_and(|action| action.token == token)
            })
            .ok_or_else(approval::gone)?;
        let (api, original) = scope(&host, terminal).ok_or_else(approval::gone)?;
        let action = entry
            .notification(token, &original)
            .ok_or_else(approval::gone)?;
        (
            terminal.clone(),
            original,
            api,
            entry.ask.clone(),
            action.path.clone(),
            action.endpoint.clone(),
        )
    };
    let at = cli_http::notification_endpoint(api, original.pid)
        .filter(|current| current == &endpoint)
        .ok_or_else(approval::gone)?;
    let pending =
        cli_http::pending_approval(api, &at, &original.sessions)?.ok_or_else(approval::gone)?;
    if pending != expected || cli_http::notice_target(&at, &pending).as_deref() != Some(&path) {
        return Err(approval::gone());
    }
    {
        let mut host = lock(shared)?;
        if !still_here(&host, &terminal, api, &original)
            || !host
                .http_asks
                .get_mut(&terminal)
                .is_some_and(|entry| entry.use_notification(token, &original, &pending))
        {
            return Err(approval::gone());
        }
    }
    // If the original request disappeared after the read, this exact ID is gone too.
    let started = Instant::now();
    cli_http::reply(api, &at, &expected.id, true, false)?;
    let mut host = lock(shared)?;
    if still_here(&host, &terminal, api, &original)
        && host.http_asks.get(&terminal).is_some_and(|entry| {
            entry.ask == expected
                && entry
                    .notification
                    .as_ref()
                    .is_some_and(|action| action.token == token)
        })
    {
        if let Some(mut entry) = host.http_asks.remove(&terminal) {
            if let Some(action) = entry.notification.as_mut() {
                action.state = State::Answered;
            }
            approval::finish_display(&mut host, &terminal, started);
            // Keep the answered ID until a new request in this turn replaces it.
            host.http_asks.insert(terminal, entry);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_is_consumed_by_its_original_request_once() {
        let original = Scope {
            target: ControlTarget {
                session: "fibo-session".into(),
                turn: "turn-1".into(),
            },
            sessions: vec!["ses_test".into()],
            pid: 42,
        };
        let expected = Asked {
            id: "per_first123".into(),
            session: "ses_test".into(),
            question: "src/main.rs".into(),
            kind: "read".into(),
            notice_path: Some("src/main.rs".into()),
            always: String::new(),
        };
        let mut entry = ScopedAsk::new(
            original.target.clone(),
            original.sessions.clone(),
            expected.clone(),
        );
        entry.notification = Some(Action {
            token: "token-issued-by-host".into(),
            path: "/repo/src/main.rs".into(),
            pid: original.pid,
            endpoint: cli_http::fixture_endpoint(),
            state: State::Offered,
        });
        let token = "token-issued-by-host";
        let mut replacement = expected.clone();
        replacement.id = "per_second123".into();
        assert!(!entry.use_notification(token, &original, &replacement));
        assert!(!entry.same_instance(&ScopedAsk::new(
            original.target.clone(),
            original.sessions.clone(),
            replacement
        )));
        let mut changed_label = expected.clone();
        changed_label.question = "Same API request with new display text".into();
        let different_children = vec!["ses_test".into(), "ses_new_child".into()];
        let label_updated = ScopedAsk::new(
            original.target.clone(),
            different_children.clone(),
            changed_label,
        );
        assert!(entry.same_instance(&label_updated));
        assert!(!entry.same_request(&label_updated));
        let mut changed_scope = original.clone();
        changed_scope.sessions = different_children;
        assert!(!entry.use_notification(token, &changed_scope, &expected));
        let mut new_scope = original.clone();
        new_scope.pid += 1;
        assert!(!entry.use_notification(token, &new_scope, &expected));
        new_scope = original.clone();
        new_scope.target.turn = "turn-2".into();
        assert!(!entry.use_notification(token, &new_scope, &expected));
        new_scope = original.clone();
        new_scope.target.session = "another-session".into();
        assert!(!entry.use_notification(token, &new_scope, &expected));
        assert!(!entry.use_notification("old-host-token", &original, &expected));
        assert!(entry.use_notification(token, &original, &expected));
        assert!(!entry.use_notification(token, &original, &expected));
    }
}
