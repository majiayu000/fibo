//! A message sent while the Agent works: queue it for after the step at hand, or put it into
//! the step now (steer). Each CLI's adapter says which keys do which (`Adapter::turn_keys`).
//! `send` with `how` pastes the text, then presses that Agent's key for it; without `how` it
//! presses Enter as before.
use super::{named, ok_reply, text};
use fibo_core::protocol::*;
use fibo_remote::protocol as rp;
use serde_json::{json, Value};
use std::io;
use std::path::Path;

/// `how` on a `send`: None when absent, so the send presses Enter as it always did.
pub(super) fn how(request: &Value) -> io::Result<Option<bool>> {
    match request.get("how").and_then(Value::as_str) {
        None => Ok(None),
        Some("queue") => Ok(Some(false)),
        Some("steer") => Ok(Some(true)),
        Some(other) => Err(io::Error::other(t!(
            "how 只能是 queue 或 steer，不是 {other}",
            other
        ))),
    }
}

/// Paste and submit at the host. Attachments and their message share one receipt.
pub(super) fn send(socket: &Path, request: &Value, client: Option<&str>) -> io::Result<Value> {
    let session = match request.get("session") {
        None => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => return Err(io::Error::other(t!("session 需要字符串"))),
    };
    let id = text(request, "terminal")?.to_owned();
    let text = text(request, "text")?.to_owned();
    let images = super::images::paths(socket, request)?;
    let steer = how(request)?;
    let submit = request["enter"].as_bool().unwrap_or(false);
    let input = if !images.is_empty() {
        Request::SendPictures(PictureInput {
            id,
            session,
            images,
            text,
            submit,
            steer,
        })
    } else if let Some(steer) = steer {
        Request::SendTurn(TurnInput {
            id,
            session,
            text,
            steer,
        })
    } else {
        Request::SendText {
            id,
            session,
            text,
            submit,
        }
    };
    let unverified = || io::Error::other(t!("无法确认原来的电脑草稿，消息未发送，请重新查看草稿"));
    let instance = request.get("draft_instance");
    let draft = match (request.get("draft"), instance) {
        (None, None) => return ok_reply(rpc(socket, &named(client, request, input))?),
        (Some(Value::String(mode)), None) if mode == "ask" => {
            Request::UnlessDraft(Box::new(input.clone()))
        }
        (Some(Value::String(mode)), Some(Value::String(seen)))
            if mode == "ask" && !seen.is_empty() =>
        {
            Request::JoinDraft {
                message: Box::new(input.clone()),
                instance: seen.clone(),
            }
        }
        // A blind join from an old phone cannot authorize whatever is there now.
        _ => return Err(unverified()),
    };
    match rpc(socket, &named(client, request, draft)) {
        Ok(Reply::DraftHeld { words, instance }) => Ok(json!(rp::Sent {
            draft: Some(words),
            draft_instance: Some(instance),
        })),
        Ok(reply) => ok_reply(reply),
        // Only a first send can take the legacy path. Never downgrade a confirmation.
        Err(e) if instance.is_none() && e.to_string().contains("unknown variant `UnlessDraft`") => {
            ok_reply(rpc(socket, &named(client, request, input))?)
        }
        Err(e) if e.to_string().contains("unknown variant `JoinDraft`") => Err(unverified()),
        Err(e) => Err(e),
    }
}

/// A complete scope is mandatory for controls. Stop and send-now require a known turn;
/// mode menus also work in a bound session that has not started a turn yet.
pub(super) fn target(request: &Value, known_turn: bool) -> io::Result<ControlTarget> {
    let session = request["session"].as_str().filter(|s| !s.is_empty());
    // A bridge predating execution identity requires "turn" and must reject
    // a new stop request instead of silently dropping its run.
    let turn_key = if request["op"] == "stop" {
        "running_turn"
    } else {
        "turn"
    };
    let turn = request[turn_key]
        .as_str()
        .filter(|turn| !known_turn || !turn.is_empty());
    match (session, turn) {
        (Some(session), Some(turn)) => Ok(ControlTarget {
            session: session.to_owned(),
            turn: turn.to_owned(),
        }),
        _ => Err(io::Error::other(t!(
            "没有收到对话和轮次，请刷新后再试；旧版手机需要更新"
        ))),
    }
}

pub(super) fn send_now(socket: &Path, request: &Value, client: Option<&str>) -> io::Result<Value> {
    let input = Request::ControlAgent {
        id: text(request, "terminal")?.to_owned(),
        target: target(request, true)?,
        action: AgentControl::SendNow,
    };
    ok_reply(rpc(socket, &named(client, request, input))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::agent::Agent;
    use fibo_host::{agent_adapter, TurnKeys};

    #[test]
    fn each_measured_cli_queues_and_steers_on_its_own_keys() {
        let keys = |a| agent_adapter(a).turn_keys();
        let claude = TurnKeys {
            queue: b"\r",
            steer: b"\x1b[13;5u",
            send_now: true,
        };
        assert_eq!(keys(Agent::Claude), Some(claude));
        let codex = TurnKeys {
            queue: b"\t",
            steer: b"\r",
            send_now: false,
        };
        assert_eq!(keys(Agent::Codex), Some(codex));
        assert_eq!(keys(Agent::Grok), None);
    }

    /// A new phone and bridge over a host from before `UnlessDraft`: it refuses the request
    /// unread, and the message then goes as it always did, under the same id.
    /// A confirmation must never follow that path.
    #[test]
    fn an_older_host_still_gets_the_message() {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let dir = std::env::temp_dir().join(format!("draft-{}", &id[..12]));
        std::fs::create_dir(&dir).unwrap();
        let socket = dir.join("s");
        let listener = fibo_platform::local::Listener::bind(&socket).unwrap();
        let host = std::thread::spawn(move || {
            [Some("UnlessDraft"), None, Some("JoinDraft")].map(|unknown| {
                let mut stream = listener.accept().unwrap();
                receive::<Request>(&mut stream).unwrap();
                let hello = Reply::Hello {
                    major: MAJOR,
                    instance: "older".into(),
                    build: Default::default(),
                };
                fibo_core::protocol::send(&mut stream, CONTROL, &hello).unwrap();
                let request: Value = receive(&mut stream).unwrap();
                let reply = match unknown {
                    Some(variant) => Reply::Error(format!(
                        "unsupported or invalid request: unknown variant `{variant}`, expected"
                    )),
                    None => Reply::Ok,
                };
                fibo_core::protocol::send(&mut stream, CONTROL, &reply).unwrap();
                request.to_string()
            })
        });
        let message = json!({"terminal":"t","text":"hi","enter":true,"draft":"ask","request":"r"});
        assert_eq!(send(&socket, &message, Some("c")).unwrap(), json!({}));
        let mut confirm = message;
        confirm["draft_instance"] = "original".into();
        let why = send(&socket, &confirm, Some("c")).unwrap_err().to_string();
        assert!(why.contains("消息未发送，请重新查看草稿"), "{why}");
        let [asked, plain, joined] = host.join().unwrap();
        assert!(joined.contains("JoinDraft"), "{joined}");
        assert!(asked.contains("UnlessDraft"), "{asked}");
        assert!(
            plain.contains("SendText") && !plain.contains("UnlessDraft"),
            "{plain}"
        );
        assert!(plain.contains("\"r\""), "{plain}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn how_is_queue_steer_or_absent() {
        assert_eq!(how(&json!({})).unwrap(), None);
        assert_eq!(how(&json!({ "how": "queue" })).unwrap(), Some(false));
        assert_eq!(how(&json!({ "how": "steer" })).unwrap(), Some(true));
        assert!(how(&json!({ "how": "now" })).is_err());
    }
}
