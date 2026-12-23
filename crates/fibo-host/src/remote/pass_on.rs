//! `passon` and `passonstart`: 交给另一个 Agent 接着做 from a phone, through the window's own
//! `Request::PassOn`. The phone reads the whole text first; the host starts it only while that
//! is still what it would say (docs/decisions/2026-12-22-pass-on.md).
use super::{named_id, text};
use fibo_core::{pass_on::PassOn, protocol::*};
use fibo_remote::protocol as rp;
use serde_json::{json, Value};
use std::io;
use std::path::Path;

/// What the new conversation would be told, and who can take it.
pub(super) fn read(socket: &Path, request: &Value) -> io::Result<Value> {
    let ControlTarget { session, turn } = super::turn_input::target(request, true)?;
    let ask = Request::PassOn(PassOn::Read {
        session: session.clone(),
        turn,
    });
    let Reply::Text(text) = rpc(socket, &ask)? else {
        return Err(io::Error::other("unexpected reply"));
    };
    let agents = (super::held::workspace(socket)?.pass_on_to(&session).iter())
        .map(|a| rp::HandoverAgent {
            id: crate::control::agent_label(*a),
            name: a.name().to_owned(),
        })
        .collect();
    Ok(json!(rp::Handover { agents, text }))
}

pub(super) fn start(socket: &Path, request: &Value, client: Option<&str>) -> io::Result<Value> {
    let ControlTarget { session, turn } = super::turn_input::target(request, true)?;
    let agent = super::writes::agent_named(socket, text(request, "to")?)?;
    // Without one a lost reply could start a second conversation on the same work.
    let named = named_id(client, request)
        .ok_or_else(|| io::Error::other(t!("缺少 {key}", key = "request")))?;
    let start = Request::PassOn(PassOn::StartNamed {
        request: RequestId {
            client: format!("passon:{}", named.client),
            id: named.id,
        },
        session,
        turn,
        agent,
        text: text(request, "text")?.to_owned(),
    });
    match rpc(socket, &start)? {
        Reply::RemoteOpened {
            terminal,
            tab,
            space,
        } => Ok(json!({ "terminal": terminal, "tab": tab, "space": space })),
        other => Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
}
