//! `AgentControl::Say`: a message a button wrote, for the conversation and turn its user was
//! looking at. A typed chat message only names the conversation (`SendText`); this one also
//! stops at a turn that has moved on, since nobody would have read it against the new one.
use super::*;

pub(in crate::host::client) fn send(
    shared: &Shared,
    id: &str,
    target: &ControlTarget,
    text: &str,
) -> io::Result<()> {
    if text.trim().is_empty() {
        return Err(io::Error::other(t!("没有要发送的文字")));
    }
    let (bound, submit) = {
        let host = lock(shared)?;
        let bound = pictures::Target::of(&host, id, target).map_err(not_typed)?;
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

/// Enter for an idle Agent; one at work gets its queue key, so the step at hand is not
/// interrupted. An Agent waiting on you gets nothing: the text would be its answer.
fn submit_key(host: &Host, id: &str, target: &ControlTarget) -> io::Result<&'static [u8]> {
    use fibo_core::status::Phase;
    let facts = host.snapshot();
    let session = agent_control::session(&facts, id, target)?;
    match fibo_core::status::of(&facts, session, fibo_core::content::now()).phase() {
        Phase::Idle => Ok(b"\r"),
        Phase::Waiting => Err(io::Error::other(t!("先处理它的提问或审批，再发送"))),
        Phase::Working => crate::agent_adapter(session.runtime)
            .turn_keys()
            .map(|keys| keys.queue)
            .ok_or_else(|| io::Error::other(t!("它正在干活，也不能排队，等这一轮结束再发"))),
    }
}
