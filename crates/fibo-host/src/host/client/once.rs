//! `Request::Once`: typing, keys or an approval answer that a resend must not repeat.
//! Its outcome goes in the same table as named edits' (`store/requests.rs`). Unlike an
//! edit it changes nothing stored, so it is marked begun before it acts and settled
//! after: a host killed in between answers a resend 「不确定」 instead of typing again.
use super::*;
use crate::store::NamedWrite;
use fibo_core::protocol::RequestId;

use fibo_core::modes::ModeRequest;
use std::sync::Condvar;

// A paste and its submit must stay together on one terminal. A resend must also wait
// for its original, even if it arrives carrying a different terminal.
static ACTIVE: Mutex<Vec<(RequestId, String)>> = Mutex::new(Vec::new());
static RELEASED: Condvar = Condvar::new();

struct NamedInput<'a>(&'a RequestId);

impl<'a> NamedInput<'a> {
    fn take(request: &'a RequestId, terminal: &str) -> Self {
        let active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        let mut active = RELEASED
            .wait_while(active, |writes| {
                writes.iter().any(|(r, t)| r == request || t == terminal)
            })
            .unwrap_or_else(|e| e.into_inner());
        active.push((request.clone(), terminal.to_owned()));
        Self(request)
    }
}

impl Drop for NamedInput<'_> {
    fn drop(&mut self) {
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        active.retain(|(r, _)| r != self.0);
        RELEASED.notify_all();
    }
}

pub(in crate::host) fn is_sending() -> bool {
    !ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
}

fn input<'a>(request: &'a RequestId, inner: &Request) -> io::Result<NamedWrite<'a>> {
    NamedWrite::new(request, ("input", inner))
}

pub(super) fn confirm_input(
    shared: &Shared,
    request: &RequestId,
    inner: &Request,
) -> io::Result<Reply> {
    let write = input(request, inner)?;
    // The screen can already reflect the keystroke while its first write is still settling.
    let active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    drop(
        RELEASED
            .wait_while(active, |writes| writes.iter().any(|(r, _)| r == request))
            .unwrap_or_else(|e| e.into_inner()),
    );
    match lock(shared)?.store.replay(write)? {
        Some(result) => result.map(|()| Reply::Ok).map_err(io::Error::other),
        None => Err(io::Error::other("no applied request")),
    }
}

pub(super) fn once(shared: &Shared, request: RequestId, inner: Request) -> io::Result<Reply> {
    // The check for a draft does not make it another message: a resend that sends both goes
    // under the same id, and so does one from before the check existed.
    let message = match &inner {
        Request::UnlessDraft(message) | Request::JoinDraft { message, .. } => message,
        other => other,
    };
    let terminal = match message {
        Request::SendText { id, .. }
        | Request::SendKeys { id, .. }
        | Request::WaitKey { id, .. }
        | Request::AnswerQuestion { id, .. }
        | Request::SendInput { id, .. }
        | Request::AnswerApproval { id, .. }
        | Request::AnswerAlways { id, .. }
        | Request::PhoneApproval {
            id, token: Some(_), ..
        }
        | Request::AnswerFirst { id, .. }
        | Request::Interrupt { id }
        | Request::Modes(ModeRequest::Options { id, .. } | ModeRequest::Set { id, .. })
        | Request::ControlAgent {
            id,
            action:
                AgentControl::Interrupt { .. }
                | AgentControl::SendNow
                | AgentControl::SetMode { .. }
                | AgentControl::Say { .. },
            ..
        } => id,
        Request::AnswerPrompt(answer) | Request::AnswerInstance { answer, .. } => &answer.id,
        Request::SendTurn(input) => &input.id,
        Request::SendPictures(input) => &input.id,
        _ => {
            return Err(io::Error::other(t!(
                "只有打字、按键和回答审批能这样带请求 id；编辑用 Edit 自己的 request"
            )))
        }
    };
    let write = input(&request, message)?;
    let _turn = NamedInput::take(&request, terminal);
    {
        let mut host = lock(shared)?;
        if let Some(first) = host.store.replay(write)? {
            return first.map(|()| Reply::Ok).map_err(io::Error::other);
        }
        // The older bridge named each attachment separately. A handoff in the middle
        // of such a send leaves an attachment receipt without the message's receipt.
        if matches!(message, Request::SendPictures(_)) {
            let first_image = RequestId {
                client: request.client.clone(),
                id: format!("{}#image0", request.id),
            };
            if host.store.settled(&first_image)?.is_some() {
                return Err(pictures::check_terminal(t!("旧版留下了附件输入记录")));
            }
        }
        host.store.started(write)?;
    }
    let result = dispatch(shared, inner);
    let mut host = lock(shared)?;
    match &result {
        // Words found in the input box: this message was not typed, and may be yet.
        Ok(Reply::DraftHeld { .. }) => host.store.forgotten(&request)?,
        Ok(_) => host.store.finished(&request, None)?,
        // An approval or trust prompt was up and nothing was typed: the phone resends
        // under the same id once it is answered, and that resend has to act.
        Err(e) if e.get_ref().is_some_and(|inner| inner.is::<NotTyped>()) => {
            host.store.forgotten(&request)?
        }
        Err(e) => host.store.finished(&request, Some(&e.to_string()))?,
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn a_saved_approval_receipt_precedes_live_prompt_checks() {
        let (mut host, root) = crate::host::tests::fixture();
        let receipt = RequestId {
            client: "approval receipt fixture".into(),
            id: "accepted".into(),
        };
        let answer = Request::AnswerPrompt(ApprovalAnswer {
            id: "no terminal in this fixture".into(),
            target: Some(ControlTarget {
                session: "fixture conversation".into(),
                turn: String::new(),
            }),
            question: "Allow the edit?".into(),
            subject: Some("README".into()),
            detail: Some("A short update".into()),
            allow: true,
            ..Default::default()
        });
        let write = NamedWrite::new(&receipt, ("input", &answer)).unwrap();
        host.store.started(write).unwrap();
        host.store.finished(&receipt, None).unwrap();
        host.store = Store::open(&root).unwrap().0;
        let shared = Arc::new(Mutex::new(host));
        let mut changed = answer.clone();
        let Request::AnswerPrompt(other) = &mut changed else {
            unreachable!()
        };
        other.allow = false;
        assert!(once(&shared, receipt.clone(), changed)
            .unwrap_err()
            .to_string()
            .contains("请求号"));
        assert!(matches!(once(&shared, receipt, answer), Ok(Reply::Ok)));
        drop(shared);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn handover_waits_for_the_receipt_after_the_last_byte() {
        let (host, root) = crate::host::tests::fixture();
        let shared = Arc::new(Mutex::new(host));
        let request = RequestId {
            client: "handover".into(),
            id: "pending".into(),
        };
        let pending = NamedInput::take(&request, "handover-receipt");
        let (old, new) = local::Stream::pair().unwrap();
        drop(new);
        // No PTY bytes remain. Handoff must still time out before contacting the peer.
        let err = super::super::hand_over_until(old, &shared, Instant::now()).unwrap_err();
        drop(pending);
        drop(shared);
        fs::remove_dir_all(root).unwrap();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut, "{err}");
    }

    #[test]
    fn named_input_waits_for_its_terminal_or_its_receipt() {
        let request = |id: &str| RequestId {
            client: "once test".into(),
            id: id.into(),
        };
        let first = request("first");
        let held = NamedInput::take(&first, "once-test-a");
        thread::scope(|scope| {
            let (entered, steps) = channel();
            for (kind, id, terminal) in [
                ("same terminal", request("second"), "once-test-a"),
                ("same receipt", first.clone(), "once-test-b"),
                ("independent", request("third"), "once-test-c"),
            ] {
                let entered = entered.clone();
                scope.spawn(move || {
                    let _input = NamedInput::take(&id, terminal);
                    entered.send(kind).unwrap();
                });
            }
            let first_step = steps.recv_timeout(Duration::from_secs(3));
            // Release before asserting so the test also terminates if all writes serialize.
            drop(held);
            assert_eq!(first_step.unwrap(), "independent");
            let mut remaining = [
                steps.recv_timeout(Duration::from_secs(3)).unwrap(),
                steps.recv_timeout(Duration::from_secs(3)).unwrap(),
            ];
            remaining.sort();
            assert_eq!(remaining, ["same receipt", "same terminal"]);
        });
    }
}
