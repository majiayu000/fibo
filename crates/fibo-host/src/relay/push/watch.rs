//! The initial Subscribe frame is a snapshot, never a fresh burst of alerts.
//! Reconnect after lag or host restart, discarding all in-memory approval handles.
use super::*;
use fibo_core::{
    hook::{Event as Hook, Notice},
    model::Workspace,
    protocol::{receive, RecognitionStatus},
};
use fibo_remote::protocol::Card;
use std::{collections::HashSet, path::PathBuf, sync::Weak, thread, time::Duration};

pub(super) fn start(socket: PathBuf, state: Weak<Mutex<State>>) -> bool {
    thread::Builder::new()
        .name("phone-notices".into())
        .spawn(move || {
            while state.strong_count() != 0 {
                let _ = listen(&socket, &state);
                let Some(hub) = state.upgrade() else { return };
                if let Ok(mut local) = hub.lock() {
                    local.pending.clear();
                }
                thread::sleep(Duration::from_secs(3));
            }
        })
        .is_ok()
}

fn listen(socket: &Path, state: &Weak<Mutex<State>>) -> io::Result<()> {
    let mut stream = remote::connect(socket, &Request::Subscribe)?;
    if !matches!(receive::<Reply>(&mut stream)?, Reply::Events(_)) {
        return Err(expired());
    }
    loop {
        let Reply::Events(notices) = receive::<Reply>(&mut stream)? else {
            return Err(expired());
        };
        let hub = state.upgrade().ok_or_else(expired)?;
        if notices.iter().any(|n| n.event == "lagged") {
            return Err(expired());
        }
        update(socket, &hub, notices, snapshot)?;
    }
}

/// The same cards as the phone. No folder names or card data cross the public relay.
fn snapshot(socket: &Path) -> io::Result<Vec<Event>> {
    let w = remote::held::workspace(socket)?;
    let seen: RecognitionStatus = match rpc(socket, &Request::RecognitionStatus)? {
        Reply::Recognition(r) => r,
        _ => return Err(expired()),
    };
    let cards = fibo_core::remote_cards::cards(&w, &seen, devices::now());
    Ok(cards.iter().filter_map(|card| event(&w, card)).collect())
}

fn event(w: &Workspace, card: &Card) -> Option<Event> {
    if card.trust.is_some() || card.update.is_some() {
        return None;
    }
    let session = card.session.as_ref()?;
    let owner = w.current_agent(&card.id)?;
    if owner.id != *session || w.session_quiet(owner) || w.terminal_quiet(&card.id) {
        return None;
    }
    let content = w.content.get(session)?;
    if !owner.managed() || content.hidden_for(owner).is_some() {
        return None;
    }
    let now = devices::now();
    // An approval keeps its own kind: it has an answer to offer.
    let reminder = (card.approval.is_none())
        .then(|| fibo_core::status::reminded_at(w, owner, now))
        .flatten();
    let (kind, hook) = if card.approval.is_some() {
        (Kind::Approval, Hook::Waiting)
    } else {
        // Plugin Done also covers a scheduled wakeup. Only alert for turns
        // the host counts as needing attention, as the desktop does.
        if !w.needs_you(owner, now) {
            return None;
        }
        let state = fibo_core::status::of(w, owner, now);
        // A plugin can track interrupted turns as done. The phone keeps
        // those in the inbox without ringing a completion alert. One put off was asked for.
        if state == fibo_core::status::Status::Paused && reminder.is_none() {
            return None;
        }
        match fibo_host::plugin_hooks::content_event(state, content)? {
            Hook::Waiting => (Kind::Waiting, Hook::Waiting),
            Hook::Error => (Kind::Error, Hook::Error),
            Hook::Done => (Kind::Done, Hook::Done),
            _ => return None,
        }
    };
    Some(Event {
        terminal: card.id.clone(),
        kind,
        target: ControlTarget {
            session: session.clone(),
            turn: w.current_turn(session).unwrap_or_default().to_owned(),
        },
        episode: match reminder {
            Some(at) => format!("reminder:{at}"),
            None => content.event_key(hook),
        },
        question: card.approval.clone(),
        action: card
            .approval
            .as_ref()
            .and_then(|_| content.wait_instance.clone()),
        reminder,
    })
}

pub(super) fn current(socket: &Path, expected: &Event) -> io::Result<bool> {
    Ok(snapshot(socket)?.contains(expected))
}

pub(super) fn update(
    socket: &Path,
    hub: &Mutex<State>,
    notices: Vec<Notice>,
    read: impl FnOnce(&Path) -> io::Result<Vec<Event>>,
) -> io::Result<()> {
    let mut relevant = Vec::new();
    let mut retired = HashSet::new();
    for n in notices {
        match n.event.as_str() {
            "started" | "session_switched" | "terminal_exited" | "approval_gone" => {
                if let Some(terminal) = n.terminal {
                    retired.insert(terminal);
                }
            }
            "waiting" | "approval" | "error" | "done" if !n.session.is_empty() => relevant.push(n),
            _ => (),
        }
    }
    let recheck = !retired.is_empty()
        && hub
            .lock()
            .map_err(|_| expired())?
            .pending
            .values()
            .any(|p| retired.contains(&p.event.terminal));
    let phones = if relevant.is_empty() {
        Vec::new()
    } else {
        devices::load_for_update(socket)?
            .into_iter()
            .filter(|d| d.push.is_some() && subscriptions::eligible(d, devices::now_ms()))
            .collect()
    };
    if phones.is_empty() && !recheck {
        return Ok(());
    }
    // A waiting hook can precede the CLI's authenticated approval read. Coalesce the
    // common case; a later independent approval event can still upgrade a plain wait.
    if relevant.iter().any(|n| n.event == "waiting") {
        thread::sleep(Duration::from_millis(200));
    }
    let events = read(socket)?;
    // The snapshot for A's waiting notice may already have delivered B. A
    // delayed removal names only the terminal, so retire just stale handles.
    if recheck {
        hub.lock()
            .map_err(|_| expired())?
            .pending
            .retain(|_, p| !retired.contains(&p.event.terminal) || events.contains(&p.event));
    }
    for event in events {
        let Some(n) = relevant.iter().find(|n| matches_event(&event, n)) else {
            continue;
        };
        let expires =
            n.at.saturating_add(push::TTL)
                .min(devices::now() + push::TTL);
        for phone in &phones {
            publish(socket, hub, phone, &event, expires)?;
        }
    }
    Ok(())
}

fn matches_event(event: &Event, n: &Notice) -> bool {
    if event.target.session != n.session || Some(&event.terminal) != n.terminal.as_ref() {
        return false;
    }
    match (event.kind, n.event.as_str()) {
        (Kind::Approval, "approval") => event.question.as_ref() == Some(&n.detail),
        (Kind::Waiting | Kind::Approval, "waiting")
        | (Kind::Error, "error")
        | (Kind::Done, "done") => true,
        _ => false,
    }
}

fn publish(
    socket: &Path,
    hub: &Mutex<State>,
    phone: &Device,
    event: &Event,
    expires: u64,
) -> io::Result<()> {
    let Some(sub) = &phone.push else {
        return Ok(());
    };
    if expires <= devices::now()
        || !event.wanted(&sub.preferences, devices::now())
        || hub
            .lock()
            .map_err(|_| expired())?
            .path(&sub.relay, &sub.preferences.project)
            .is_none()
    {
        return Ok(());
    }
    let mut alert = Pending {
        device: phone.id.clone(),
        revision: sub.revision.clone(),
        event: event.clone(),
        expires,
        offer: None,
        opened: false,
        claim: None,
    };
    if event.kind == Kind::Approval && phone.role.allows("pushanswer") {
        // Old hosts and CLIs without an authenticated, single-file read only get a
        // normal notification opening the conversation. Never infer an action from text.
        if let Ok(Reply::ApprovalNotification { token, subject }) =
            rpc(socket, &alert.request(None))
        {
            alert.offer = Some(Offer {
                token,
                path: subject,
            });
        }
    }
    // Serialize the final pairing read and enqueue against the opt-out acknowledgement.
    let mut state = hub.lock().map_err(|_| expired())?;
    if let Ok(current) = subscriptions::lookup(socket, &alert.device, &alert.revision) {
        state.send(&current, alert, devices::now());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::model::Edit;

    fn waiting(w: &Workspace) -> Option<Event> {
        fibo_core::remote_cards::cards(w, &RecognitionStatus::default(), devices::now())
            .iter()
            .find(|c| c.id == "pty-waiting")
            .and_then(|c| event(w, c))
    }

    #[test]
    fn a_background_wakeup_and_a_deferred_question_do_not_ring() {
        let w = fibo_core::sample::every_state();
        let cards =
            fibo_core::remote_cards::cards(&w, &RecognitionStatus::default(), devices::now());
        for id in ["pty-background", "pty-deferred", "pty-hidden"] {
            let card = cards.iter().find(|c| c.id == id).unwrap();
            assert!(!card.needs_you);
            assert!(event(&w, card).is_none(), "{id}");
        }
    }

    #[test]
    fn an_interruption_is_a_hook_event_but_not_a_done_alert() {
        use fibo_core::{content::Turn, status};
        let mut w = fibo_core::sample::every_state();
        let card = |w: &Workspace| {
            fibo_core::remote_cards::cards(w, &RecognitionStatus::default(), devices::now())
                .into_iter()
                .find(|c| c.id == "pty-review")
                .unwrap()
        };
        assert_eq!(event(&w, &card(&w)).unwrap().kind, Kind::Done);
        Arc::make_mut(w.content.get_mut("review").unwrap()).turn = Turn::Interrupted;
        let paused = card(&w);
        assert!(paused.needs_you);
        assert_eq!(paused.status.as_deref(), Some(status::Status::Paused.key()));
        assert_eq!(
            fibo_host::plugin_hooks::content_event(status::Status::Paused, &w.content["review"]),
            Some(Hook::Done)
        );
        assert!(event(&w, &paused).is_none());
        Arc::make_mut(w.content.get_mut("review").unwrap()).approval = "src/lib.rs".into();
        assert_eq!(event(&w, &card(&w)).unwrap().kind, Kind::Approval);
    }

    #[test]
    fn a_turn_put_off_rings_when_its_time_comes_stopped_ones_too() {
        use fibo_core::{content::Turn, model::Outcome};
        let mut w = fibo_core::sample::every_state();
        let now = devices::now();
        let read = |w: &Workspace| {
            fibo_core::remote_cards::cards(w, &RecognitionStatus::default(), devices::now())
                .iter()
                .find(|c| c.id == "pty-review")
                .and_then(|c| event(w, c))
        };
        assert_eq!(read(&w).unwrap().reminder, None);
        let off = |until| Outcome::Deferred {
            reason: "later".into(),
            until,
        };
        // As the subscriber sees it: silent while it is put off, then news once more.
        let mut hooks = fibo_host::plugin_hooks::Hooks::default();
        w.change_outcome("review", off(now + 3600), now, "test")
            .unwrap();
        hooks.changes(&w);
        assert_eq!(read(&w), None);
        w.change_outcome("review", off(now), now, "test").unwrap();
        assert!(w.expire_outcomes(now));
        let told = hooks.changes(&w);
        assert!(told.iter().any(|p| p.session == "review"));
        let ring = read(&w).unwrap();
        assert_eq!((ring.kind, ring.reminder), (Kind::Done, Some(now)));
        assert_eq!(ring.episode, format!("reminder:{now}"));
        Arc::make_mut(w.content.get_mut("review").unwrap()).turn = Turn::Interrupted;
        assert_eq!(read(&w).unwrap().reminder, Some(now));
    }

    #[test]
    fn an_ordinary_wait_is_not_an_approval_until_the_card_has_a_real_question() {
        // Guessing from a waiting status, omitting the dialog key, or surfacing a
        // muted room would change the full sequence below.
        let mut w = fibo_core::sample::every_state();
        w.spaces.push(fibo_core::model::Space {
            id: "second".into(),
            name: "second".into(),
            cwd: "/second".into(),
        });
        let c = Arc::make_mut(w.content.get_mut("waiting").unwrap());
        c.turn_key = "round-a".into();
        c.turn_started = 1000;
        c.waiting_episode = 4;
        let initial = waiting(&w);
        let c = Arc::make_mut(w.content.get_mut("waiting").unwrap());
        c.approval = "src/lib.rs".into();
        c.approval_kind = "read".into();
        let later = waiting(&w);
        w.edit(Edit::SetSpaceQuiet {
            id: "space".into(),
            quiet: true,
        })
        .unwrap();
        let plain = Event {
            terminal: "pty-waiting".into(),
            target: ControlTarget {
                session: "waiting".into(),
                turn: "round-a".into(),
            },
            kind: Kind::Waiting,
            episode: "waiting:round-a:1000:4".into(),
            question: None,
            action: None,
            reminder: None,
        };
        let approval = Event {
            kind: Kind::Approval,
            question: Some("src/lib.rs".into()),
            ..plain.clone()
        };
        assert_eq!(
            [initial, later, waiting(&w)],
            [Some(plain), Some(approval), None]
        );
    }

    #[test]
    fn approval_notices_cannot_be_redirected_to_another_conversation_with_matching_words() {
        // Dropping the original terminal, owner, kind or question guard breaks one of these cases.
        let alert = Event {
            terminal: "t".into(),
            target: ControlTarget {
                session: "s".into(),
                turn: "turn-a".into(),
            },
            kind: Kind::Approval,
            episode: "episode-1".into(),
            question: Some("one".into()),
            action: None,
            reminder: None,
        };
        let matched = |event: &str, terminal: &str, session: &str, detail: &str| {
            let mut n = Notice::named(event, 1000);
            n.terminal = Some(terminal.to_owned());
            n.session = session.to_owned();
            n.detail = detail.to_owned();
            matches_event(&alert, &n)
        };
        assert_eq!(
            [
                matched("waiting", "t", "s", "generic"),
                matched("approval", "t", "s", "one"),
                matched("approval", "other", "s", "one"),
                matched("approval", "t", "other", "one"),
                matched("approval", "t", "s", "other"),
                matched("done", "t", "s", "one"),
            ],
            [true, true, false, false, false, false]
        );
    }
}
