//! `UnlessDraft` and `JoinDraft`: chat from someone who cannot see the terminal. Words
//! left half-written in the input box would go out joined to it, so it is held back, nothing
//! typed, until they say to send both. A review card cannot join a draft: the PTY writer
//! checks that separately in `say::still_waits`. A direct `fibo send` is unchanged.
use super::*;

/// How much of the words a phone is shown.
const SHOWN: usize = 200;

/// Words still in the box this soon after the last input may be the message just sent, which
/// the CLI has not taken out yet. Two in a row, as an outbox sends them, meet that.
const TAKEN: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub(in crate::host::client) enum Check {
    Direct,
    Ask,
    Join(String),
}

pub(in crate::host::client) fn send(
    shared: &Shared,
    message: Request,
    check: Check,
) -> io::Result<Reply> {
    let terminal = match &message {
        Request::SendText { id, .. } => id,
        Request::SendTurn(input) => &input.id,
        Request::SendPictures(input) => &input.id,
        _ => return Err(io::Error::other(t!("只有聊天消息能这样发"))),
    };
    let started = Instant::now();
    loop {
        let result = send_once(shared, &message, &check);
        let held = result.as_ref().err().and_then(|e| {
            let refused = e.get_ref()?.downcast_ref::<NotTyped>()?;
            refused.draft.clone()
        });
        let Some((words, instance)) = held else {
            return result.map(|()| Reply::Ok);
        };
        let input_at = match lock(shared)?.terminals.get(terminal) {
            Some(live) => lock(live)?.input_at,
            None => None,
        };
        let fresh = input_at.is_some_and(|at| at.elapsed() < TAKEN);
        if matches!(check, Check::Join(_)) || !fresh || started.elapsed() >= TAKEN {
            return Ok(Reply::DraftHeld { words, instance });
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn send_once(shared: &Shared, message: &Request, check: &Check) -> io::Result<()> {
    match message {
        Request::SendText {
            id,
            text,
            submit,
            session,
        } => {
            let to = MessageTarget::Session(session.as_deref(), check);
            send_message(shared, id, text, submit.then_some(b"\r".as_slice()), to)
        }
        Request::SendTurn(TurnInput {
            session,
            id,
            text,
            steer,
        }) => {
            let key = turn_submit(shared, id, text, *steer).map_err(not_typed)?;
            let to = MessageTarget::Session(session.as_deref(), check);
            send_message(shared, id, text, Some(key), to)
        }
        Request::SendPictures(input) => pictures::send(shared, input, check.clone()),
        _ => unreachable!("send lets only messages in"),
    }
}

/// Words someone has not sent yet are why it was not typed.
pub(in crate::host) fn held(e: &io::Error) -> bool {
    e.get_ref()
        .and_then(|inner| inner.downcast_ref::<NotTyped>())
        .is_some_and(|refused| refused.draft.is_some())
}

fn unverified() -> io::Error {
    not_typed(io::Error::other(t!(
        "无法确认原来的电脑草稿，消息未发送，请重新查看草稿"
    )))
}

impl Check {
    /// Called by the PTY writer just before the first byte, after any earlier writes.
    pub(in crate::host::client) fn at_writer(&self, host: &Host, id: &str) -> io::Result<()> {
        if matches!(self, Self::Direct) {
            return Ok(());
        }
        let live = lock(host.terminals.get(id).ok_or_else(unverified)?)?;
        if matches!(self, Self::Join(_)) && !host.owns_input(id, &live) {
            return Err(unverified());
        }
        self.in_box(host, id, &live)
    }

    pub(super) fn in_box(&self, host: &Host, id: &str, live: &Live) -> io::Result<()> {
        use sha2::{Digest, Sha256};
        if matches!(self, Self::Direct) {
            return Ok(());
        }
        let agent = (host.workspace.current_agent(id).map(|s| s.runtime))
            .or_else(|| host.recognition.terminal_agents.get(id).copied());
        let words = agent.and_then(|agent| {
            crate::agents::draft(&live.vt, agent).unwrap_or_else(|error| {
                log::warn!("terminal {id}: its input box could not be read: {error}");
                None
            })
        });
        // An unknown layout still permits an ordinary message. A confirmation always
        // needs the exact draft, including when the user cleared it on the computer.
        let Some(words) = words else {
            return match self {
                Self::Join(_) => Err(unverified()),
                _ => Ok(()),
            };
        };
        // As for a wait, a different binding cannot inherit a confirmation. Count
        // edits too: an identical replacement or a pending redraw can look the same.
        let run = host.run_token(id).ok_or_else(unverified)?;
        let input = live.input.input_counter().load(Ordering::Relaxed);
        let hash = Sha256::new()
            .chain_update(&host.instance)
            .chain_update(run)
            .chain_update(input.to_le_bytes())
            .chain_update(&words);
        let instance = format!("{:x}", hash.finalize());
        if matches!(self, Self::Join(seen) if *seen == instance) {
            return Ok(());
        }
        let preview = fibo_core::content::short(&fibo_core::redact::redact_rows(&words), SHOWN);
        Err(io::Error::other(NotTyped {
            why: t!("终端输入框里有没发的字，没有发送").into(),
            draft: Some((preview, instance)),
        }))
    }
}
