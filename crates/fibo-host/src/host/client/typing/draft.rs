//! `Request::UnlessDraft`: a chat message from someone who cannot see the terminal. Words
//! left half-written in the input box would go out joined to it, so it is held back, nothing
//! typed, until they say to send both. Someone at the terminal sees that box, and the other
//! ways in (`fibo send`, the window's own cards) keep sending as they did.
use super::*;

/// How much of the words a phone is shown.
const SHOWN: usize = 200;

/// Words still in the box this soon after the last input may be the message just sent, which
/// the CLI has not taken out yet. Two in a row, as an outbox sends them, meet that.
const TAKEN: Duration = Duration::from_secs(2);

pub(in crate::host::client) fn send(shared: &Shared, message: Request) -> io::Result<Reply> {
    let terminal = match &message {
        Request::SendText { id, .. } => id,
        Request::SendTurn(input) => &input.id,
        Request::SendPictures(input) => &input.id,
        _ => return Err(io::Error::other(t!("只有聊天消息能这样发"))),
    };
    let started = Instant::now();
    loop {
        let result = send_once(shared, &message);
        let held = result.as_ref().err().and_then(|e| {
            let refused = e.get_ref()?.downcast_ref::<NotTyped>()?;
            refused.draft.clone()
        });
        let Some(words) = held else {
            return result.map(|()| Reply::Ok);
        };
        let input_at = match lock(shared)?.terminals.get(terminal) {
            Some(live) => lock(live)?.input_at,
            None => None,
        };
        let fresh = input_at.is_some_and(|at| at.elapsed() < TAKEN);
        if !fresh || started.elapsed() >= TAKEN {
            return Ok(Reply::DraftHeld { words });
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn send_once(shared: &Shared, message: &Request) -> io::Result<()> {
    match message {
        Request::SendText {
            id,
            text,
            submit,
            session,
        } => {
            let to = MessageTarget::UnlessDraft(session.as_deref());
            send_message(shared, id, text, submit.then_some(b"\r".as_slice()), to)
        }
        Request::SendTurn(TurnInput {
            session,
            id,
            text,
            steer,
        }) => {
            let key = turn_submit(shared, id, text, *steer).map_err(not_typed)?;
            let to = MessageTarget::UnlessDraft(session.as_deref());
            send_message(shared, id, text, Some(key), to)
        }
        Request::SendPictures(input) => pictures::send(shared, input, true),
        _ => unreachable!("send lets only messages in"),
    }
}

/// For the writer, right before the first byte. An Agent, page or layout whose box is not
/// known for certain lets the message through, as before this check existed.
pub(in crate::host::client) fn none_left(host: &Host, id: &str) -> io::Result<()> {
    match host.terminals.get(id) {
        Some(live) => none_in(host, id, &*lock(live)?),
        None => Ok(()),
    }
}

/// Words someone has not sent yet are why it was not typed.
pub(in crate::host) fn held(e: &io::Error) -> bool {
    e.get_ref()
        .and_then(|inner| inner.downcast_ref::<NotTyped>())
        .is_some_and(|refused| refused.draft.is_some())
}

pub(super) fn none_in(host: &Host, id: &str, live: &Live) -> io::Result<()> {
    let agent = (host.workspace.current_agent(id).map(|s| s.runtime))
        .or_else(|| host.recognition.terminal_agents.get(id).copied());
    let Some(agent) = agent else {
        return Ok(());
    };
    let words = match crate::agents::draft(&live.vt, agent) {
        Ok(Some(words)) => words,
        Ok(None) => return Ok(()),
        Err(error) => {
            log::warn!("terminal {id}: its input box could not be read: {error}");
            return Ok(());
        }
    };
    Err(io::Error::other(NotTyped {
        why: t!("终端输入框里有没发的字，没有发送").into(),
        draft: Some(fibo_core::content::short(
            &fibo_core::redact::redact(&words),
            SHOWN,
        )),
    }))
}
