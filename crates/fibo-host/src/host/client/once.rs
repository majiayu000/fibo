//! `Request::Once`: typing, keys or an approval answer that a resend must not repeat.
//! Its outcome goes in the same table as named edits' (`store/requests.rs`). Unlike an
//! edit it changes nothing stored, so it is marked begun before it acts and settled
//! after: a host killed in between answers a resend 「不确定」 instead of typing again.
use super::*;
use fibo_core::protocol::RequestId;

/// One named act at a time, so a resend arriving while the first still runs waits for
/// its outcome instead of acting beside it.
static TURN: Mutex<()> = Mutex::new(());

pub(super) fn once(shared: &Shared, request: RequestId, inner: Request) -> io::Result<Reply> {
    if !matches!(
        inner,
        Request::SendText { .. }
            | Request::SendTurn(..)
            | Request::SendKeys { .. }
            | Request::SendInput { .. }
            | Request::AnswerApproval { .. }
            | Request::AnswerAlways { .. }
            | Request::AnswerShownApproval { .. }
            | Request::AnswerTrust { .. }
            | Request::Interrupt { .. }
            | Request::Modes(_)
    ) {
        return Err(io::Error::other(t!(
            "只有打字、按键和回答审批能这样带请求 id；编辑用 Edit 自己的 request"
        )));
    }
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(first) = lock(shared)?.store.settled(&request)? {
        return first.map(|()| Reply::Ok).map_err(io::Error::other);
    }
    lock(shared)?.store.started(&request)?;
    let typing_text = matches!(inner, Request::SendText { .. } | Request::SendTurn(..));
    let result = dispatch(shared, inner);
    let mut host = lock(shared)?;
    match &result {
        Ok(_) => host.store.applied(&request)?,
        // An approval or trust prompt was up and nothing was typed: the phone resends
        // under the same id once it is answered, and that resend has to act.
        Err(e) if e.get_ref().is_some_and(|inner| inner.is::<NotTyped>()) => {
            host.store.forgotten(&request)?
        }
        Err(e)
            if e.get_ref()
                .is_some_and(|inner| inner.is::<super::typing::MaybeTyped>()) =>
        {
            // Preserve the pending row. A paste or Enter may already have reached the PTY.
        }
        Err(e) if typing_text => host.store.refused_before_typing(&request, &e.to_string())?,
        Err(e) => host.store.refused(&request, &e.to_string())?,
    }
    result
}
