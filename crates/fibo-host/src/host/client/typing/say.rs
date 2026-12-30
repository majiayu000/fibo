//! `AgentControl::Say`: a message a button wrote, for the conversation and turn its user was
//! looking at. A typed chat message only names the conversation (`SendText`); this one also
//! stops at a turn that has moved on, since nobody would have read it against the new one.
use super::*;

/// Whether a message would be typed into `id` now: an approval or a menu takes none.
pub(in crate::host) fn takes_a_message(host: &Host, id: &str) -> io::Result<()> {
    let terminal =
        (host.terminals.get(id)).ok_or_else(|| io::Error::other("terminal not found"))?;
    message_allowed(host, &*lock(terminal)?, id)
}

pub(in crate::host::client) fn send(
    shared: &Shared,
    id: &str,
    target: &ControlTarget,
    text: &str,
    idle_input: Option<u64>,
) -> io::Result<()> {
    if text.trim().is_empty() {
        return Err(not_typed(io::Error::other(t!("没有要发送的文字"))));
    }
    let (bound, submit) = {
        let host = lock(shared)?;
        let mut bound = pictures::Target::of(&host, id, target).map_err(not_typed)?;
        bound.review = idle_input;
        (bound, submit_key(&host, id, target).map_err(not_typed)?)
    };
    // The target a picture message uses: conversation, turn and terminal are checked before
    // the paste and again before the key, with the open menu each time.
    send_message(
        shared,
        id,
        text,
        Some(submit),
        MessageTarget::Pictures(&bound),
    )
    .map_err(|why| {
        if not_typed_error(&why) {
            return why;
        }
        io::Error::other(t!(
            "没有确认发出（{why}）。输入框里可能留着这段文字，请先打开终端检查",
            why
        ))
    })
}

/// Text the user ticked to go out once a condition holds, minutes or days later
/// (`host/scheduled`), to the turn they ticked.
pub(in crate::host) fn send_scheduled(
    shared: &Shared,
    id: &str,
    text: &str,
    target: &ControlTarget,
) -> io::Result<()> {
    let mut bound = pictures::Target::of(&*lock(shared)?, id, target).map_err(not_typed)?;
    bound.unattended = true;
    send_message(
        shared,
        id,
        text,
        Some(b"\r"),
        MessageTarget::Pictures(&bound),
    )
}

/// What a message written with nobody there needs besides its turn and no open menu: an
/// Agent at rest, and before the paste an empty input box, whose words the Enter would send
/// along. `idle_input` cannot say either: it counts input since a card was looked at, and only
/// for a turn that waits for review, while this one ended on an error, perhaps days ago.
pub(in crate::host::client) fn left_alone(
    host: &Host,
    id: &str,
    target: &ControlTarget,
    pasting: bool,
) -> io::Result<()> {
    report_allowed(host, id, target)?;
    if pasting {
        crate::host::scheduled::box_empty(host, id)?;
    }
    Ok(())
}

/// Whether the screen of `id` shows something of its Agent's waiting for an answer.
pub(in crate::host) fn prompt_shown(host: &Host, live: &live::Live, id: &str) -> bool {
    message_allowed(host, live, id).is_err()
}

/// At the PTY writer, the counter catches input since the card was read. Only the box
/// itself can show words left there earlier. By Enter, only our paste may have intervened.
pub(in crate::host::client) fn still_waits(
    host: &Host,
    id: &str,
    target: &ControlTarget,
    input: u64,
    pasting: bool,
) -> io::Result<()> {
    let facts = host.snapshot();
    let session = agent_control::session(&facts, id, target)?;
    if let Some(why) = fibo_core::status::reply_refusal(&facts, session, fibo_core::content::now())
    {
        return Err(io::Error::other(why));
    }
    let current = facts.review_input(&session.id);
    if !pasting {
        return if current == Some(input.wrapping_add(1)) {
            Ok(())
        } else {
            Err(io::Error::other(t!("粘贴后终端里又有新输入，没有按回车")))
        };
    }
    if current != Some(input) {
        return Err(io::Error::other(t!(
            "你看过之后终端里又有新输入，没有发送：先打开看一下"
        )));
    }
    let terminal = host
        .terminals
        .get(id)
        .ok_or_else(|| io::Error::other("terminal not found"))?;
    if crate::agents::review_draft(&lock(terminal)?.vt, session.runtime, input != 0)? {
        return Err(io::Error::other(t!("终端输入框里有没发的字，没有发送")));
    }
    Ok(())
}

/// Enter for an idle Agent; one at work gets its queue key, so the step at hand is not
/// interrupted. An Agent waiting on you gets nothing: the text would be its answer.
fn submit_key(host: &Host, id: &str, target: &ControlTarget) -> io::Result<&'static [u8]> {
    use fibo_core::status::Phase;
    let facts = host.snapshot();
    let session = agent_control::session(&facts, id, target)?;
    match fibo_core::status::of(&facts, session, fibo_core::content::now()).phase() {
        Phase::Idle => Ok(b"\r"),
        Phase::Waiting => Err(io::Error::other(t!("它有问题在等你，答完才能发送"))),
        Phase::Working => crate::agent_adapter(session.runtime)
            .turn_keys()
            .map(|keys| keys.queue)
            .ok_or_else(|| io::Error::other(t!("它正在干活，也不能排队，等这一轮结束再发"))),
    }
}
