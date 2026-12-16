//! The initial Subscribe frame is a snapshot, never a fresh burst of alerts.
//! Reconnect after lag or host restart, discarding all in-memory approval handles.
use super::*;
use fibo_core::{
    hook::{Event as Hook, Notice},
    model::Workspace,
    protocol::{receive, RecognitionStatus},
};
use fibo_remote::protocol::Card;
use std::{path::PathBuf, sync::Weak, thread, time::Duration};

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
        update(socket, &hub, notices)?;
    }
}

/// The same cards as the phone. No folder names or card data cross the public relay.
fn snapshot(socket: &Path) -> io::Result<(Workspace, Vec<Card>)> {
    let w = remote::held::workspace(socket)?;
    let seen: RecognitionStatus = match rpc(socket, &Request::RecognitionStatus)? {
        Reply::Recognition(r) => r,
        _ => return Err(expired()),
    };
    let cards = fibo_core::remote_cards::cards(&w, &seen, devices::now());
    Ok((w, cards))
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
    let (kind, hook) = if card.approval.is_some() {
        (Kind::Approval, Hook::Waiting)
    } else {
        let state = fibo_core::status::of(w, owner, devices::now());
        // A plugin can track interrupted turns as done. The phone keeps
        // those in the inbox without ringing a completion alert.
        if state == fibo_core::status::Status::Paused {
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
        episode: content.event_key(hook),
        question: card.approval.clone(),
    })
}

pub(super) fn current(socket: &Path, expected: &Event) -> io::Result<bool> {
    let (w, cards) = snapshot(socket)?;
    Ok(cards
        .iter()
        .find(|c| c.id == expected.terminal)
        .and_then(|c| event(&w, c))
        .as_ref()
        == Some(expected))
}

fn update(socket: &Path, hub: &Mutex<State>, notices: Vec<Notice>) -> io::Result<()> {
    let mut relevant = Vec::new();
    {
        let mut state = hub.lock().map_err(|_| expired())?;
        for n in notices {
            match n.event.as_str() {
                "started" | "session_switched" | "terminal_exited" | "approval_gone" => {
                    state
                        .pending
                        .retain(|_, p| Some(&p.event.terminal) != n.terminal.as_ref());
                }
                "waiting" | "approval" | "error" | "done" if !n.session.is_empty() => {
                    relevant.push(n)
                }
                _ => (),
            }
        }
    }
    if relevant.is_empty() {
        return Ok(());
    }
    let phones = devices::load_for_update(socket)?;
    let phones = phones
        .into_iter()
        .filter(|d| d.push.is_some() && subscriptions::eligible(d, devices::now_ms()))
        .collect::<Vec<_>>();
    if phones.is_empty() {
        return Ok(());
    }
    // A waiting hook can precede the CLI's authenticated approval read. Coalesce the
    // common case; a later independent approval event can still upgrade a plain wait.
    if relevant.iter().any(|n| n.event == "waiting") {
        thread::sleep(Duration::from_millis(200));
    }
    let (w, cards) = snapshot(socket)?;
    for card in &cards {
        let Some(event) = event(&w, card) else {
            continue;
        };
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
        || !sub.preferences.accepts(event.kind, devices::now())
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
