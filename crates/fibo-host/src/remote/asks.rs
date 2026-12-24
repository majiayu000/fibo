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
    let mut agent = None;
    if let Ok(w) = super::held::workspace(socket) {
        if let Some(s) = w.current_agent(terminal) {
            agent = Some(s.runtime);
            if let Some(ask) = w.content.get(&s.id).and_then(|c| asked_over_api(c)) {
                return Ok(ask);
            }
            // The host takes no answer for a plan, whatever its menu looks like.
            if (w.content.get(&s.id)).is_some_and(|c| fibo_host::content::waits_on_plan(c)) {
                return Err(io::Error::other(t!("画面上现在没有审批")));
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

// Paired answers must carry a request name. A full terminal viewer may
// still type immediate keys. Old multi-step phone input can only query a receipt.
pub(super) fn check_phone_request(op: &str, request: &Value) -> io::Result<()> {
    if (matches!(
        op,
        "answer" | "trust" | "update" | "hooks" | "stop" | "input"
    ) || (op == "keys" && (!request["keys"].is_array() || request.get("request").is_some())))
        && request["request"].as_str().is_none_or(str::is_empty)
    {
        return Err(io::Error::other(t!(
            "手机和电脑的 Fibo 协议不一致，请把两端更新到同一版本"
        )));
    }
    Ok(())
}

pub(super) fn input(
    socket: &Path,
    client: Option<&str>,
    request: &Value,
    paired: bool,
) -> io::Result<Value> {
    let id = text(request, "terminal")?.to_owned();
    let inner = if request["op"] == "input" {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(text(request, "data")?)
            .map_err(|e| io::Error::other(t!("data 不是 base64：{e}", e)))?;
        Request::SendInput { id, bytes }
    } else {
        keys(id, request)?
    };
    match &inner {
        Request::SendInput { .. } if paired => return replay_input(socket, client, request, inner),
        Request::SendKeys { .. } if paired && request.get("request").is_some() => {
            return replay_input(socket, client, request, inner);
        }
        Request::SendInput { id, bytes } => super::guard::check_input_bytes(socket, id, bytes)?,
        Request::SendKeys { .. } => super::modes::not_cycling(socket, request)?,
        _ => {}
    }
    ok_reply(rpc(socket, &named(client, request, inner))?)
}

fn replay_input(
    socket: &Path,
    client: Option<&str>,
    request: &Value,
    inner: Request,
) -> io::Result<Value> {
    let Some(id) = super::named_id(client, request) else {
        return Err(io::Error::other(t!(
            "手机和电脑的 Fibo 协议不一致，请把两端更新到同一版本"
        )));
    };
    let reply = rpc(
        socket,
        &Request::ConfirmInput {
            request: id,
            inner: Box::new(inner),
        },
    )
    .map_err(|e| io::Error::other(t!("旧版手机的输入未重发，请核对终端并更新手机：{e}", e)))?;
    ok_reply(reply)
}

fn keys(id: String, request: &Value) -> io::Result<Request> {
    use fibo_remote::ops::KeyInput;
    let keys = match serde_json::from_value::<KeyInput>(request["keys"].clone())
        .map_err(|_| io::Error::other(t!("keys 需要字符串数组")))?
    {
        KeyInput::Manual(keys) => Request::SendKeys { id, keys },
        KeyInput::Answer {
            session,
            turn,
            instance,
            answer,
        } => Request::AnswerQuestion {
            id,
            target: ControlTarget { session, turn },
            instance,
            answer,
        },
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

/// A startup prompt has no conversation yet. Paired clients echo the identity
/// of that exact prompt. Only direct terminal commands can ask about the current one.
fn first_answer(request: &Value, paired: bool) -> io::Result<Request> {
    use fibo_remote::ops::FirstChoice;
    let op = text(request, "op")?;
    let choice: FirstChoice = serde_json::from_value(request[op].clone()).map_err(|_| {
        io::Error::other(match op {
            "trust" => t!("trust 需要 true 或 false"),
            "hooks" => t!("hooks 需要 false"),
            _ => t!("update 需要 true 或 false"),
        })
    })?;
    let (accept, instance) = match choice {
        FirstChoice::Observed { accept, instance } if !instance.is_empty() => {
            (accept, Some(instance))
        }
        FirstChoice::Direct(value) if !paired => (value, None),
        _ => {
            return Err(io::Error::other(t!(
                "手机和电脑的 Fibo 协议不一致，请把两端更新到同一版本"
            )))
        }
    };
    let answer = match op {
        "trust" => FirstAnswer::Trust {
            folder: text(request, "folder")?.into(),
            trust: accept,
        },
        // What they run cannot be read from here, and they run outside the sandbox.
        "hooks" if accept => {
            return Err(io::Error::other(t!(
                "hook 要在电脑上看过才能信任，这里只能先不用它们"
            )))
        }
        "hooks" => FirstAnswer::SkipHooks,
        _ => FirstAnswer::Update { update: accept },
    };
    Ok(Request::AnswerFirst {
        id: text(request, "terminal")?.into(),
        instance,
        answer,
    })
}

/// The host checks the actual picker just before writing. Look up the receipt
/// there first, so a replay after the picker went away keeps its original result.
pub(super) fn first(
    socket: &Path,
    request: &Value,
    client: Option<&str>,
    paired: bool,
) -> io::Result<Value> {
    let id = text(request, "terminal")?;
    let answer = first_answer(request, paired)?;
    ok_reply(rpc(socket, &named(client, request, answer))?)?;
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let tail = screen(socket, id)
            .map_err(|e| io::Error::other(t!("按键已发送，无法确认提示是否已关闭：{e}", e)))?;
        let visible = match request["op"].as_str() {
            Some("trust") => screen_ask::trust_screen(&tail).is_some(),
            Some("hooks") => screen_ask::hooks_screen(&tail).is_some(),
            _ => screen_ask::update_screen(&tail).is_some(),
        };
        if !visible {
            return Ok(json!({}));
        }
        if Instant::now() >= until {
            return Err(io::Error::other(t!(
                "按键发了，但画面上还在问，请打开终端看一眼"
            )));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

#[cfg(test)]
mod api_tests {
    use super::*;
    use fibo_core::content::Content;
    #[test]
    fn an_unbound_phone_replies_to_one_startup_prompt_only() {
        for op in ["trust", "update"] {
            let mut request = json!({"op":op, "terminal":"t", "folder":"/tmp"});
            request[op] = json!(true);
            assert!(first_answer(&request, true).is_err());
            assert!(first_answer(&request, false).is_ok());
            request[op] = json!({"accept":true,"instance":"observed"});
            assert!(
                matches!(first_answer(&request, true), Ok(Request::AnswerFirst{instance:Some(key),..}) if key=="observed")
            );
        }
    }

    #[test]
    fn hooks_can_be_left_out_from_a_phone_but_never_trusted() {
        let ask = |accept: bool| {
            let choice = json!({"accept":accept,"instance":"observed"});
            first_answer(&json!({"op":"hooks", "terminal":"t", "hooks":choice}), true)
        };
        assert!(matches!(
            ask(false),
            Ok(Request::AnswerFirst { instance: Some(key), answer: FirstAnswer::SkipHooks, .. }) if key == "observed"
        ));
        assert!(ask(true).is_err(), "they run outside the sandbox");
    }

    #[test]
    fn paired_answers_are_named_but_manual_viewer_keys_are_immediate() {
        for op in [
            "answer", "trust", "update", "hooks", "stop", "input", "keys",
        ] {
            let mut value = json!({"keys":{"key":"2"}});
            assert!(check_phone_request(op, &value).is_err());
            value["request"] = json!("");
            assert!(check_phone_request(op, &value).is_err());
            value["request"] = json!("original");
            check_phone_request(op, &value).unwrap();
        }
        check_phone_request("keys", &json!({"keys":["up"]})).unwrap();
    }

    #[test]
    fn a_wait_key_cannot_downgrade_to_a_manual_key() {
        let mut request = json!({"keys":{"session":"s","turn":"","key":"2","instance":"one"}});
        assert!(!request["keys"].is_array());
        assert!(
            matches!(keys("t".into(),&request),Ok(Request::WaitKey{instance,target,key,..}) if instance=="one" && key=="2" && target.session=="s")
        );
        request["keys"]["answer"] = json!("literal 2");
        assert!(keys("t".into(), &request).is_err());
        request["keys"].as_object_mut().unwrap().remove("key");
        assert!(
            matches!(keys("t".into(), &request), Ok(Request::AnswerQuestion{answer, ..}) if answer=="literal 2")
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
