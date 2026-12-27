//! Phone offers are independent of desktop notification claims. Keys can move
//! between screens, so a phone notification can only reply to one authenticated
//! CLI request ID. Nothing here accepts a terminal key or "always".
use super::*;
use crate::devices;
use fibo_remote::ops::push::TTL;

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    device: String,
    revision: String,
    terminal: String,
    target: ControlTarget,
    sessions: Vec<String>,
    pid: u32,
    instance: uuid::Uuid,
    wait_instance: String,
    asked: Asked,
}

#[derive(Clone, PartialEq, Eq)]
struct Offer {
    scope: Scope,
    endpoint: cli_http::Endpoint,
    path: String,
    expires: u64,
}

/// This table lives exactly as long as the supervisor and is not copied on takeover.
#[derive(Default)]
pub(in crate::host) struct Offers {
    active: HashMap<String, Offer>,
    spent: HashMap<(u32, String, String), u64>,
}

impl Offer {
    fn instance(&self) -> (u32, String, String) {
        (
            self.scope.pid,
            self.scope.asked.session.clone(),
            self.scope.asked.id.clone(),
        )
    }
}

impl Offers {
    fn reserve(&mut self, offer: Offer, now: u64) -> Option<String> {
        self.active.retain(|_, other| other.expires > now);
        self.spent.retain(|_, until| *until > now);
        if offer.expires <= now
            || offer.expires.saturating_sub(now) > TTL
            || self.active.len() + self.spent.len() >= 1024
            || self.spent.contains_key(&offer.instance())
        {
            return None;
        }
        if let Some((token, _)) = self.active.iter().find(|(_, current)| **current == offer) {
            return Some(token.clone());
        }
        let token = uuid::Uuid::new_v4().simple().to_string();
        self.active.insert(token.clone(), offer);
        Some(token)
    }

    fn consume(&mut self, token: &str, seen: &Offer, now: u64) -> bool {
        if seen.expires <= now || self.active.get(token) != Some(seen) {
            return false;
        }
        // Invalidate every phone's outstanding offer for this exact request before POST.
        self.spent.insert(seen.instance(), now.saturating_add(TTL));
        self.active.retain(|_, other| {
            other.scope.pid != seen.scope.pid
                || other.scope.asked.id != seen.scope.asked.id
                || other.scope.asked.session != seen.scope.asked.session
        });
        true
    }
}

fn scope(host: &Host, request: &Request) -> Option<(&'static Answers, Scope)> {
    let Request::PhoneApproval {
        id,
        target,
        question,
        device,
        revision,
        ..
    } = request
    else {
        return None;
    };
    let (api, pid, owner) = host.answers_of(id)?;
    let entry = host.shown_http_ask(id)?;
    let ask = &entry.ask;
    if !owner.managed()
        || !host.terminals.contains_key(id)
        || host.workspace.session_quiet(owner)
        || host.workspace.terminal_quiet(id)
        || host.approval_target(id).as_ref() != Some(target)
        || owner.cli_session_id != ask.session
        || ask.question != *question
        || ask.kind != "read"
        || ask.notice_path.is_none()
    {
        return None;
    }
    Some((
        api,
        Scope {
            device: device.clone(),
            revision: revision.clone(),
            terminal: id.clone(),
            target: target.clone(),
            sessions: host.approval_sessions(owner).map(str::to_owned).collect(),
            pid: pid?,
            instance: entry.instance,
            wait_instance: host.wait_instance(id)?,
            asked: ask.clone(),
        },
    ))
}

fn paired(remote: &remote::Supervisor, scope: &Scope) -> bool {
    devices::push::lookup(&remote.socket(), &scope.device, &scope.revision).is_ok_and(|d| {
        d.role.allows("pushanswer") && d.push.is_some_and(|p| p.preferences.notify.approval)
    })
}

pub(in crate::host) fn handle(
    shared: &Shared,
    remote: &Arc<remote::Supervisor>,
    request: Request,
) -> io::Result<Reply> {
    let Request::PhoneApproval { token, expires, .. } = &request else {
        return Err(approval::gone());
    };
    let (api, original) = {
        let host = lock(shared)?;
        scope(&host, &request).ok_or_else(approval::gone)?
    };
    if !paired(remote, &original) || *expires <= devices::now() {
        return Err(approval::gone());
    }
    let endpoint = cli_http::notification_endpoint(api, original.pid).ok_or_else(approval::gone)?;
    let pending = cli_http::pending_approval(api, &endpoint, &original.sessions)
        .ok()
        .flatten()
        .filter(|v| v == &original.asked)
        .ok_or_else(approval::gone)?;
    let path = cli_http::notice_target(&endpoint, &pending).ok_or_else(approval::gone)?;
    // The path declared by the CLI must be the subject shown in the foreground review.
    if pending.question != path && pending.notice_path.as_deref() != Some(&pending.question) {
        return Err(approval::gone());
    }
    let offer = Offer {
        scope: original,
        endpoint,
        path,
        expires: *expires,
    };
    {
        let mut host = lock(shared)?;
        if !host.confirmed_pid(&offer.scope.terminal, offer.scope.pid)
            || !host
                .shown_http_ask(&offer.scope.terminal)
                .is_some_and(|entry| entry.endpoint == offer.endpoint)
            || !scope(&host, &request)
                .is_some_and(|(active, s)| std::ptr::eq(active, api) && s == offer.scope)
            || !paired(remote, &offer.scope)
        {
            return Err(approval::gone());
        }
        let mut offers = remote.push.lock().map_err(|_| approval::gone())?;
        let Some(token) = token else {
            let subject = offer.path.clone();
            let token = offers
                .reserve(offer, devices::now())
                .ok_or_else(approval::gone)?;
            return Ok(Reply::ApprovalNotification { token, subject });
        };
        if !offers.consume(token, &offer, devices::now())
            || !host
                .http_asks
                .get_mut(&offer.scope.terminal)
                .is_some_and(ScopedAsk::take)
        {
            return Err(approval::gone());
        }
    }
    let started = Instant::now();
    cli_http::reply(api, &offer.endpoint, &pending, true, false)
        .map_err(|_| io::Error::other("phone approval result unavailable"))?;
    lock(shared)?.finish_http(&offer.scope.terminal, offer.scope.instance, started);
    Ok(Reply::Ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer() -> Offer {
        Offer {
            scope: Scope {
                device: "alpha".into(),
                revision: "one".into(),
                terminal: "t".into(),
                target: ControlTarget {
                    session: "owner".into(),
                    turn: "turn-1".into(),
                },
                sessions: vec!["ses_1".into()],
                pid: 123,
                instance: uuid::Uuid::nil(),
                wait_instance: "original-read".into(),
                asked: Asked {
                    scope: [0; 32],
                    id: "per_abc".into(),
                    session: "ses_1".into(),
                    question: "src/lib.rs".into(),
                    kind: "read".into(),
                    menu_pattern: Some("src/lib.rs".into()),
                    notice_path: Some("src/lib.rs".into()),
                    always: String::new(),
                },
            },
            endpoint: cli_http::fixture_endpoint(),
            path: "/fixture/src/lib.rs".into(),
            expires: 1300,
        }
    }

    #[test]
    fn phone_offers_bind_the_original_authenticated_instance_and_its_displayed_scope() {
        // Comparing only the question would pass a different CLI request through.
        let mut offers = Offers::default();
        let original = offer();
        let token = offers.reserve(original.clone(), 1000).unwrap();
        let changes: [fn(&mut Offer); 11] = [
            |v| v.scope.device = "beta".into(),
            |v| v.scope.revision = "new".into(),
            |v| v.scope.pid = 124,
            |v| v.scope.sessions.push("child".into()),
            |v| v.scope.target.session = "another".into(),
            |v| v.scope.target.turn = "turn-2".into(),
            |v| v.scope.wait_instance = "changed-menu".into(),
            |v| v.scope.asked.id = "per_other".into(),
            |v| v.scope.asked.session = "ses_other".into(),
            |v| v.path = "/different/src/lib.rs".into(),
            |v| v.scope.terminal = "other".into(),
        ];
        assert_eq!(
            changes.map(|change| {
                let mut changed = original.clone();
                change(&mut changed);
                offers.consume(&token, &changed, 1001)
            }),
            [false; 11]
        );
        assert_eq!(
            [
                offers.consume("wrong", &original, 1001),
                offers.consume(&token, &original, 1300),
                offers.consume(&token, &original, 1299),
                offers.consume(&token, &original, 1299),
            ],
            [false, false, true, false]
        );
    }

    #[test]
    fn a_consumed_request_cannot_be_reoffered_to_the_same_or_another_device() {
        // A per-token lock alone would allow a second phone or a fresh enrollment to approve twice.
        let mut offers = Offers::default();
        let first = offer();
        let mut second = first.clone();
        second.scope.device = "beta".into();
        let first_token = offers.reserve(first.clone(), 1000).unwrap();
        let second_token = offers.reserve(second.clone(), 1000).unwrap();
        assert_eq!(
            offers.reserve(first.clone(), 1001),
            Some(first_token.clone())
        );
        assert_eq!(
            [
                offers.consume(&first_token, &first, 1001),
                offers.consume(&second_token, &second, 1001)
            ],
            [true, false]
        );
        let mut reissued = second.clone();
        reissued.scope.revision = "new-generation".into();
        assert_eq!(
            [
                offers.reserve(first, 1002),
                offers.reserve(second.clone(), 1002),
                offers.reserve(reissued, 1002)
            ],
            [None, None, None]
        );
        second.scope.asked.id = "per_next".into();
        let next = offers.reserve(second.clone(), 1002).unwrap();
        assert_eq!(
            [
                offers.consume(&second_token, &second, 1003),
                offers.consume(&next, &second, 1003)
            ],
            [false, true]
        );
        assert_eq!(
            offers.active.keys().collect::<Vec<_>>(),
            Vec::<&String>::new()
        );
    }

    #[test]
    fn a_stale_or_overlong_approval_cannot_be_issued() {
        // Omitting either edge of the TTL check would return a fresh live token.
        let mut offers = Offers::default();
        assert_eq!(
            [999, 1000, 1301, u64::MAX]
                .map(|expires| offers.reserve(Offer { expires, ..offer() }, 1000)),
            [None, None, None, None]
        );
    }
}
