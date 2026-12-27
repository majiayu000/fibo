//! An approval notification can answer its original CLI request by ID, without sending keys.
use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Action {
    token: String,
    wait_instance: String,
    pid: u32,
    endpoint: cli_http::Endpoint,
    path: String,
}

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    target: ControlTarget,
    wait_instance: Option<String>,
    sessions: Vec<String>,
    run: String,
    pid: u32,
}

fn scope(host: &Host, terminal: &str) -> Option<(&'static Answers, Scope)> {
    let (api, pid, owner) = host.answers_of(terminal)?;
    if !host.workspace.settings.notifications
        || !owner.managed()
        || owner.cli_session_id.is_empty()
        || !host.terminals.contains_key(terminal)
        || !host.waits.contains_key(terminal)
        || (host.http_asks.contains_key(terminal) && host.ask_for_wait(terminal).is_none())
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
            wait_instance: host.wait_instance(terminal),
            sessions: host.approval_sessions(owner).map(str::to_owned).collect(),
            pid: pid?,
            run: host.run_token(terminal)?.into(),
        },
    ))
}

fn still_here(host: &Host, terminal: &str, api: &Answers, original: &Scope) -> bool {
    host.confirmed_pid(terminal, original.pid)
        && scope(host, terminal).is_some_and(|(current_api, current)| {
            std::ptr::eq(api, current_api) && current == *original
        })
}

impl ScopedAsk {
    fn notification(&self, token: &str, scope: &Scope) -> Option<&Action> {
        self.notification.as_ref().filter(|action| {
            !self.consumed()
                && action.token == token
                && scope.wait_instance.as_ref() == Some(&action.wait_instance)
                && action.pid == scope.pid
                && self.run == scope.run
                && self.target == scope.target
                && self.sessions == scope.sessions
        })
    }

    fn use_notification(&mut self, token: &str, scope: &Scope, asked: &Asked) -> bool {
        if self.ask != *asked || self.notification(token, scope).is_none() {
            return false;
        }
        self.take()
    }
}

/// Fetch the details on the claim itself. The initial screen event can precede the
/// host's normal async API observation, and a desktop snapshot cannot authorize a later ask.
pub(in crate::host) fn notification(shared: &Shared, session: &str, key: &str) -> Option<Reply> {
    let (terminal, api, original, before) = {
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
        let before = host.http_asks.get(&terminal).cloned();
        (terminal, api, original, before)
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
    if !host.workspace.settings.notifications
        || !client::current_notification(&host.snapshot(), session, key)
        || !still_here(&host, &terminal, api, &original)
        || host.http_asks.get(&terminal) != before.as_ref()
    {
        return None;
    }
    let token = uuid::Uuid::new_v4().simple().to_string();
    let pid = original.pid;
    let mut entry = ScopedAsk::new(
        original.target,
        original.sessions,
        asked,
        original.run,
        at.clone(),
    );
    if host.http_asks.get(&terminal).is_some_and(|current| {
        current.same_instance(&entry)
            && current
                .notification
                .as_ref()
                .is_some_and(|action| action.pid == pid)
    }) {
        return None;
    }
    let first = before.is_none();
    if let Some(current) = before {
        if current.consumed() || !current.same_request(&entry) {
            return None;
        }
        entry.instance = current.instance;
    }
    // The first claim can itself supply the provider ID needed for a wait instance.
    host.set_http_ask(terminal.clone(), entry);
    if first {
        host.bump_overlay_revision().ok()?;
    }
    let wait_instance = host.wait_instance(&terminal)?;
    host.http_asks.get_mut(&terminal)?.notification = Some(Action {
        token: token.clone(),
        wait_instance,
        pid,
        endpoint: at,
        path,
    });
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
    let instance = {
        let mut host = lock(shared)?;
        if !still_here(&host, &terminal, api, &original) {
            return Err(approval::gone());
        }
        let entry = host
            .http_asks
            .get_mut(&terminal)
            .ok_or_else(approval::gone)?;
        if !entry.use_notification(token, &original, &pending) {
            return Err(approval::gone());
        }
        entry.instance
    };
    // If the original request disappeared after the read, this exact ID is gone too.
    let started = Instant::now();
    cli_http::reply(api, &at, &expected, true, false)?;
    lock(shared)?.finish_http(&terminal, instance, started);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_is_consumed_by_its_original_request_once() {
        let original = Scope {
            wait_instance: Some("original-read".into()),
            target: ControlTarget {
                session: "fibo-session".into(),
                turn: "turn-1".into(),
            },
            sessions: vec!["ses_test".into()],
            pid: 42,
            run: "fixture-run".into(),
        };
        let expected = Asked {
            scope: [0; 32],
            id: "per_first123".into(),
            session: "ses_test".into(),
            question: "src/main.rs".into(),
            kind: "read".into(),
            menu_pattern: Some("src/main.rs".into()),
            notice_path: Some("src/main.rs".into()),
            always: String::new(),
        };
        let mut entry = ScopedAsk::new(
            original.target.clone(),
            original.sessions.clone(),
            expected.clone(),
            original.run.clone(),
            cli_http::fixture_endpoint(),
        );
        entry.notification = Some(Action {
            token: "token-issued-by-host".into(),
            wait_instance: "original-read".into(),
            path: "/repo/src/main.rs".into(),
            pid: original.pid,
            endpoint: cli_http::fixture_endpoint(),
        });
        let token = "token-issued-by-host";
        let mut replacement = expected.clone();
        replacement.id = "per_second123".into();
        assert!(!entry.use_notification(token, &original, &replacement));
        assert!(!entry.same_instance(&ScopedAsk::new(
            original.target.clone(),
            original.sessions.clone(),
            replacement,
            original.run.clone(),
            cli_http::fixture_endpoint(),
        )));
        let mut changed_label = expected.clone();
        changed_label.question = "Same API request with new display text".into();
        let different_children = vec!["ses_test".into(), "ses_new_child".into()];
        let label_updated = ScopedAsk::new(
            original.target.clone(),
            different_children.clone(),
            changed_label,
            original.run.clone(),
            cli_http::fixture_endpoint(),
        );
        assert!(entry.same_instance(&label_updated));
        assert!(!entry.same_request(&label_updated));
        let mut changed_scope = original.clone();
        changed_scope.sessions = different_children;
        assert!(!entry.use_notification(token, &changed_scope, &expected));
        let mut new_scope = original.clone();
        new_scope.wait_instance = Some("changed-menu".into());
        assert!(!entry.use_notification(token, &new_scope, &expected));
        new_scope.wait_instance = None;
        assert!(!entry.use_notification(token, &new_scope, &expected));
        new_scope = original.clone();
        new_scope.pid += 1;
        assert!(!entry.use_notification(token, &new_scope, &expected));
        new_scope = original.clone();
        new_scope.target.turn = "turn-2".into();
        assert!(!entry.use_notification(token, &new_scope, &expected));
        new_scope = original.clone();
        new_scope.target.session = "another-session".into();
        assert!(!entry.use_notification(token, &new_scope, &expected));
        assert!(!entry.use_notification("old-host-token", &original, &expected));
        let mut answered_elsewhere = entry.clone();
        assert!(answered_elsewhere.take());
        assert!(!answered_elsewhere.use_notification(token, &original, &expected));
        assert!(entry.use_notification(token, &original, &expected));
        assert!(!entry.take(), "a pending notification POST owns the reply");
        assert!(!entry.use_notification(token, &original, &expected));
    }
}
