//! `ask`: what a screen asks of its user, read here so a phone never parses a terminal.
use super::{named, ok_reply, text};
use fibo_core::protocol::*;
use fibo_host::screen_ask;
use fibo_remote::protocol as rp;
use serde_json::{json, Value};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

/// Rows read for a prompt: a long command stands far above its question.
const ROWS: usize = 400;

fn screen(socket: &Path, terminal: &str) -> io::Result<String> {
    let read = Request::ReadScreen {
        id: terminal.to_owned(),
        rows: ROWS,
    };
    match rpc(socket, &read)? {
        Reply::Text(t) => Ok(t),
        other => Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
}

/// What a CLI's own API said it asks, as the host put it on the card. Only the card decides:
/// this process lives on the relay and may have read the plugins before one was updated, and
/// then asking its registry reads the wrong screen, and the phone says nothing was read.
fn asked_over_api(c: &fibo_core::content::Content) -> Option<rp::Ask> {
    (!c.approval.is_empty() && !c.approval_kind.is_empty()).then(|| rp::Ask {
        question: c.approval.clone(),
        kind: c.approval_kind.clone(),
        subject: c.approval.clone(),
        always: (!c.approval_always.is_empty()).then(|| c.approval_always.clone()),
        ..Default::default()
    })
}

fn read_ask(socket: &Path, terminal: &str) -> io::Result<rp::Ask> {
    if let Ok(w) = super::held::workspace(socket) {
        let c = w.current_agent(terminal).and_then(|s| w.content.get(&s.id));
        if let Some(ask) = c.and_then(|c| (asked_over_api)(c)) {
            return Ok(ask);
        }
    }
    let tail = screen(socket, terminal)?;
    screen_ask::approval_details(&tail)
}

pub(super) fn ask(socket: &Path, terminal: &str, request: &Value) -> io::Result<Value> {
    // Older clients only know how to read the terminal. A scoped client requires the host
    // to confirm its target, even when the relay still runs a binary from before this read.
    if request.get("session").is_none() && request.get("turn").is_none() {
        return Ok(json!(read_ask(socket, terminal)?));
    }
    let target = super::turn_input::target(request, false)?;
    let read = Request::ReadApproval {
        id: terminal.to_owned(),
        target: target.clone(),
    };
    match rpc(socket, &read)? {
        Reply::Approval(ask) => {
            let mut value = json!(ask);
            value["session"] = json!(target.session);
            value["turn"] = json!(target.turn);
            Ok(value)
        }
        Reply::Error(e) => Err(io::Error::other(e)),
        other => Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
}

/// An `answer` carrying the `subject` its client showed answers that one or nothing: the
/// question is the same words for every command, and the Agent may have moved on since. So
/// with the `always_label` its button read: what it grants is what the person agreed to.
pub(super) fn same_subject(socket: &Path, terminal: &str, request: &Value) -> io::Result<()> {
    let (showed, label) = (
        request["subject"].as_str(),
        request["always_label"].as_str(),
    );
    if showed.is_none() && label.is_none() {
        return Ok(());
    }
    let now = read_ask(socket, terminal)?;
    if showed.is_some_and(|s| s != now.subject) {
        return Err(io::Error::other(t!(
            "画面上的审批已经换了一条，请重新看一眼"
        )));
    }
    if label.is_some_and(|l| now.always.as_deref() != Some(l)) {
        return Err(io::Error::other(t!("菜单上这一项已经变了，请重新看一眼")));
    }
    Ok(())
}

/// How long a `trust` watches for the prompt to go.
const TRUST_WAIT: Duration = Duration::from_secs(5);

/// `trust`: answers the 「trust this folder?」 on the screen. The host reads the screen around
/// each key; this replies once the prompt is gone and says so if it is not.
pub(super) fn trust(socket: &Path, request: &Value, client: Option<&str>) -> io::Result<Value> {
    let id = text(request, "terminal")?.to_owned();
    let answer = Request::AnswerTrust {
        id: id.clone(),
        folder: text(request, "folder")?.to_owned(),
        trust: (request["trust"].as_bool())
            .ok_or_else(|| io::Error::other(t!("trust 需要 true 或 false")))?,
    };
    ok_reply(rpc(socket, &named(client, request, answer))?)?;
    let until = Instant::now() + TRUST_WAIT;
    while screen_ask::trust_screen(&screen(socket, &id)?).is_some() {
        if Instant::now() >= until {
            return Err(io::Error::other(t!(
                "按键发了，但画面上还在问，请打开终端看一眼"
            )));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Ok(json!({}))
}

/// `update`: answers an Agent's 「update now?」 before any conversation. The keys go only
/// while that menu is on the screen: a late tap's Esc would otherwise interrupt the turn
/// that started meanwhile. Its options take their number (Codex 0.17x, tried 12-02), so
/// 「update」 does not depend on where the cursor sits; Esc is its own 「skip」.
pub(super) fn update(socket: &Path, request: &Value, client: Option<&str>) -> io::Result<Value> {
    let id = text(request, "terminal")?.to_owned();
    let update = (request["update"].as_bool())
        .ok_or_else(|| io::Error::other(t!("update 需要 true 或 false")))?;
    if screen_ask::update_screen(&screen(socket, &id)?).is_none() {
        return Err(io::Error::other(t!("它已经不在问要不要更新了")));
    }
    let keys = vec![if update { "1" } else { "esc" }.to_owned()];
    let press = Request::SendKeys {
        id: id.clone(),
        keys,
    };
    ok_reply(rpc(socket, &named(client, request, press))?)?;
    let until = Instant::now() + TRUST_WAIT;
    while screen_ask::update_screen(&screen(socket, &id)?).is_some() {
        if Instant::now() >= until {
            return Err(io::Error::other(t!(
                "按键发了，但画面上还在问，请打开终端看一眼"
            )));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Ok(json!({}))
}

#[cfg(test)]
mod api_tests {
    use super::*;
    use fibo_core::content::Content;
    /// Undoing this for a registry lookup brings back 「电脑没读出它要做什么」 on a real phone
    /// whenever the plugin was updated after the relay process started (2026-11-07).
    #[test]
    fn an_approval_from_the_api_is_read_off_the_card() {
        let c = Content {
            approval: "echo hi".into(),
            approval_kind: "bash".into(),
            approval_always: "以后都允许 echo *".into(),
            ..Default::default()
        };
        let ask = asked_over_api(&c).unwrap();
        assert_eq!(ask.subject, "echo hi");
        assert_eq!(ask.always.as_deref(), Some("以后都允许 echo *"));
        let from_screen = Content {
            approval: "Do you want to proceed?".into(),
            ..Default::default()
        };
        assert_eq!(asked_over_api(&from_screen), None, "the screen says more");
    }
}
