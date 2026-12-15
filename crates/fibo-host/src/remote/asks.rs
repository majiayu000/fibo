//! `ask`: what a screen asks of its user, read here so a phone never parses a terminal.
use super::{named, named_id, ok_reply, text};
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
    let mut agent = None;
    if let Ok(w) = super::held::workspace(socket) {
        if let Some(s) = w.current_agent(terminal) {
            agent = Some(s.runtime);
            if let Some(ask) = w.content.get(&s.id).and_then(|c| asked_over_api(c)) {
                return Ok(ask);
            }
        }
    }
    let tail = screen(socket, terminal)?;
    screen_ask::approval_details_for(agent, &tail)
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

pub(super) fn keys(id: String, request: &Value) -> io::Result<Request> {
    use fibo_remote::ops::KeyInput;
    let keys = match serde_json::from_value::<KeyInput>(request["keys"].clone())
        .map_err(|_| io::Error::other(t!("keys 需要字符串数组")))?
    {
        KeyInput::Manual(keys) => Request::SendKeys { id, keys },
        KeyInput::Menu {
            session,
            turn,
            instance,
            key,
        } => Request::WaitKey {
            id,
            target: ControlTarget { session, turn },
            instance,
            key,
        },
    };
    Ok(keys)
}

pub(super) fn answer(
    socket: &Path,
    request: &Value,
    client: Option<&str>,
    device: Option<&(String, String)>,
) -> io::Result<Value> {
    let client = device.map(|(id, _)| id.as_str()).or(client);
    let answer = answer_request(request, device.is_some())?;
    ok_reply(rpc(socket, &named(client, request, answer))?)
}

fn answer_request(request: &Value, paired: bool) -> io::Result<Request> {
    let target = (paired || request.get("session").is_some() || request.get("turn").is_some())
        .then(|| super::turn_input::target(request, false))
        .transpose()?;
    let shown = |field| {
        request
            .get(field)
            .map(|_| text(request, field).map(str::to_owned))
            .transpose()
    };
    let always = request["always"].as_bool().unwrap_or(false);
    let allow = match request["allow"].as_bool() {
        Some(false) if always => {
            return Err(io::Error::other(t!("always 只能和 allow: true 一起")))
        }
        None if always && target.is_none() => true,
        Some(allow) => allow,
        None => return Err(io::Error::other(t!("answer 需要 allow: true 或 false"))),
    };
    let always_label = shown("always_label")?;
    if target.is_some() && always && always_label.as_deref().is_none_or(str::is_empty) {
        return Err(io::Error::other(t!("这个审批没有「不再询问」这一项")));
    }
    use fibo_remote::ops::ApprovalQuestion;
    let (question, instance) =
        match serde_json::from_value::<ApprovalQuestion>(request["question"].clone())
            .map_err(io::Error::other)?
        {
            ApprovalQuestion::Observed { text, instance }
                if target.is_some() && !instance.is_empty() =>
            {
                (text, Some(instance))
            }
            ApprovalQuestion::Unscoped(text) if !paired && target.is_none() => (text, None),
            _ => {
                return Err(io::Error::other(t!(
                    "手机和电脑的 Fibo 协议不一致，请把两端更新到同一版本"
                )))
            }
        };
    let answer = ApprovalAnswer {
        target,
        id: text(request, "terminal")?.to_owned(),
        question,
        subject: shown("subject")?,
        detail: shown("detail")?,
        always_label,
        allow,
        always,
    };
    Ok(match instance {
        Some(instance) => Request::AnswerInstance { instance, answer },
        None => Request::AnswerPrompt(answer),
    })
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
        if named_id(client, request)
            .is_some_and(|id| matches!(rpc(socket, &Request::ConfirmApplied(id)), Ok(Reply::Ok)))
        {
            return Ok(json!({}));
        }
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
    #[test]
    fn a_wait_key_cannot_downgrade_to_a_manual_key() {
        let request = json!({"keys":{"session":"s","turn":"","key":"2","instance":"one"}});
        assert!(!request["keys"].is_array());
        assert!(
            matches!(keys("t".into(),&request),Ok(Request::WaitKey{instance,target,key,..}) if instance=="one" && key=="2" && target.session=="s")
        );
        assert!(keys(
            "t".into(),
            &json!({"keys":{"session":"s","turn":"","key":"2"}})
        )
        .is_err());
        assert!(matches!(
            keys("t".into(), &json!({"keys":["up"]})),
            Ok(Request::SendKeys { .. })
        ));
    }

    #[test]
    fn a_paired_phone_needs_the_displayed_scope() {
        let mut request = json!({
            "terminal": "fixture",
            "question": "Allow the edit?",
            "subject": "README",
            "detail": "A short update",
            "allow": true,
        });
        let Request::AnswerPrompt(legacy) = answer_request(&request, false).unwrap() else {
            panic!("legacy unpaired request");
        };
        assert!(legacy.target.is_none());
        assert!(answer_request(&request, true).is_err());
        request["session"] = json!("fixture session");
        request["turn"] = json!("");
        assert!(
            answer_request(&request, true).is_err(),
            "scope alone cannot distinguish identical requests"
        );
        request["question"] = json!({"text":"Allow the edit?","instance":"original-prompt"});
        assert!(
            text(&request, "question").is_err(),
            "an old bridge must fail closed"
        );
        let Request::AnswerInstance {
            answer: scoped,
            instance,
        } = answer_request(&request, true).unwrap()
        else {
            panic!("scoped phone request");
        };
        assert_eq!(instance, "original-prompt");
        assert_eq!(
            scoped.target,
            Some(ControlTarget {
                session: "fixture session".into(),
                turn: String::new(),
            })
        );
        assert_eq!(scoped.detail.as_deref(), Some("A short update"));
        request["always"] = json!(true);
        assert!(answer_request(&request, true).is_err());
        request["always_label"] = json!("Always allow this kind of edit");
        assert!(answer_request(&request, true).is_ok());
    }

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
