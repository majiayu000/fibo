//! Remote session guardrails: quiet-space enforcement for paired devices, raw-input
//! Shift+Tab blocking, and bounded concurrency for streams and background read ops.
use super::{Access, Out};
use fibo_core::model::Workspace;
use serde_json::{json, Value};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

/// Maximum concurrent streams (`events` + `watch`) per remote session.
pub(super) const MAX_STREAMS: usize = 32;
/// Maximum concurrent offloaded background requests (`usage`, `toolcalls`, `diff`, etc.)
/// per remote session so a client cannot spawn unbounded OS threads.
pub(super) const MAX_BG_OPS: usize = 16;

#[derive(Clone, Default)]
pub(super) struct BgLimit {
    active: Arc<AtomicUsize>,
}

pub(super) struct BgPermit {
    active: Arc<AtomicUsize>,
}

impl BgLimit {
    pub(super) fn try_acquire(&self, max: usize) -> Option<BgPermit> {
        let mut cur = self.active.load(Ordering::Relaxed);
        loop {
            if cur >= max {
                return None;
            }
            match self.active.compare_exchange_weak(
                cur,
                cur + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    return Some(BgPermit {
                        active: Arc::clone(&self.active),
                    });
                }
                Err(next) => cur = next,
            }
        }
    }
}

impl Drop for BgPermit {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Ops that target an existing terminal or conversation and must respect a space's quiet state
/// for paired remote devices. (`spacequiet` and `open` stay allowed so a phone can wake a
/// space intentionally.)
fn checks_quiet_target(op: &str) -> bool {
    matches!(
        op,
        "read"
            | "watch"
            | "chat"
            | "diff"
            | "file"
            | "ask"
            | "suggestion"
            | "toolcalls"
            | "toolcall"
            | "backfill"
            | "send"
            | "sendnow"
            | "keys"
            | "input"
            | "answer"
            | "pushanswer"
            | "modes"
            | "setmode"
            | "trust"
            | "update"
            | "hooks"
            | "stop"
            | "end"
            | "outcome"
            | "continueafter"
            | "passon"
            | "passonstart"
    )
}

pub(super) fn check_quiet(
    socket: &Path,
    op: &str,
    request: &Value,
    access: &Access,
) -> io::Result<()> {
    if access.device.is_none() || !checks_quiet_target(op) {
        return Ok(());
    }
    let terminal = request["terminal"].as_str().filter(|s| !s.is_empty());
    let session = request["session"].as_str().filter(|s| !s.is_empty());
    if terminal.is_none() && session.is_none() {
        return Ok(());
    }
    let w = super::held::workspace(socket)?;
    check_quiet_workspace(&w, terminal, session)
}

fn check_quiet_workspace(
    w: &Workspace,
    terminal: Option<&str>,
    session: Option<&str>,
) -> io::Result<()> {
    if let Some(t) = terminal {
        if w.terminal_quiet(t) {
            return Err(io::Error::other(t!("这个空间已经先不管了")));
        }
    }
    if let Some(id) = session {
        if w.agent_sessions
            .iter()
            .find(|s| s.id == id)
            .is_some_and(|s| w.session_quiet(s))
        {
            return Err(io::Error::other(t!("这个空间已经先不管了")));
        }
    }
    Ok(())
}

/// Detects Shift+Tab sequences in raw terminal bytes: standard CSI Z (`\x1b[Z`),
/// modified CSI (`\x1b[1;2Z`), and Kitty keyboard protocol CSI u (`\x1b[9;2u`).
fn contains_shift_tab(bytes: &[u8]) -> bool {
    bytes.windows(3).any(|w| w == b"\x1b[Z")
        || bytes
            .windows(6)
            .any(|w| w == b"\x1b[1;2Z" || w == b"\x1b[9;2u")
}

/// Blocks raw `input` bytes from bypassing `keys`'s Shift+Tab permission-cycling guard.
pub(super) fn check_input_bytes(socket: &Path, terminal: &str, bytes: &[u8]) -> io::Result<()> {
    if contains_shift_tab(bytes) {
        super::modes::not_cycling_terminal(socket, terminal)?;
    }
    Ok(())
}

/// Read-only / slow ops offloaded off the sequential `worker` thread so interactive writes
/// (`answer`, `send`, `stop`) never wait behind git diffs, file reads, log scans, or audio
/// transcription.
pub(super) fn is_bg_op(op: &str) -> bool {
    matches!(
        op,
        "usage"
            | "toolcalls"
            | "toolcall"
            | "backfill"
            | "diff"
            | "dirs"
            | "file"
            | "transcribe"
            | "agents"
            | "passon"
            | "search"
    )
}

pub(super) fn spawn_bg(
    limit: &BgLimit,
    id: u64,
    op: &str,
    request: Value,
    socket: PathBuf,
    out: Out,
    access: Access,
) -> io::Result<()> {
    let Some(permit) = limit.try_acquire(MAX_BG_OPS) else {
        return Err(io::Error::other(t!("后台请求太多，请稍后再试")));
    };
    let op = op.to_owned();
    thread::spawn(move || {
        let _permit = permit;
        let result =
            check_quiet(&socket, &op, &request, &access).and_then(|()| match op.as_str() {
                "usage" => super::usage::usage(&request),
                "toolcalls" => super::tools::tool_calls(&socket, &request),
                "toolcall" => super::tools::tool_call(&socket, &request),
                "backfill" => super::chat::backfill(&socket, &request),
                "diff" => super::diff::diff(&socket, &request, access.role),
                "dirs" => super::dirs::dirs(&socket, &request),
                "file" => super::file::file(&socket, &request),
                "agents" => super::agents::agents(&socket),
                "passon" => super::pass_on::read(&socket, &request),
                "search" => super::search::search(&socket, &request),
                "transcribe" => super::transcribe::transcribe(&socket, &request),
                _ => Err(io::Error::other("unsupported background op")),
            });
        let _ = out.send(match result {
            Ok(ok) => json!({ "id": id, "ok": ok }),
            Err(e) => json!({ "id": id, "error": e.to_string() }),
        });
    });
    Ok(())
}

/// Resolves the client identity attached to write receipts (`RequestId`): a paired remote
/// device is always pinned to its authenticated device id, ignoring any `hello.client` claim.
pub(super) fn client_id(access: &Access, request: &Value) -> Option<String> {
    access
        .device
        .as_ref()
        .map(|(id, _)| id.clone())
        .or_else(|| {
            request["client"]
                .as_str()
                .filter(|c| !c.is_empty())
                .map(str::to_owned)
        })
}

/// Shuts down an open stream or marks an in-flight connecting stream cancelled, without
/// leaving immortal tombstones for unknown or already-closed stream ids.
pub(super) fn close_stream(streams: &super::Streams, s: u64) {
    if let Ok(mut r) = streams.lock() {
        match r.open.remove(&s) {
            Some(Some(sock)) => {
                let _ = sock.shutdown(std::net::Shutdown::Both);
            }
            _ if r.opening.contains(&s) => {
                r.open.insert(s, None);
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::model::Edit;

    #[test]
    fn contains_shift_tab_detects_escape_variants() {
        assert!(contains_shift_tab(b"\x1b[Z"));
        assert!(contains_shift_tab(b"abc\x1b[Zdef"));
        assert!(contains_shift_tab(b"\x1b[1;2Z"));
        assert!(contains_shift_tab(b"\x1b[9;2u"));
        assert!(!contains_shift_tab(b"\t"));
        assert!(!contains_shift_tab(b"\x1b[A"));
        assert!(!contains_shift_tab(b"hello world\r"));
    }

    #[test]
    fn bg_limit_caps_concurrent_tasks_and_releases_on_drop() {
        let limit = BgLimit::default();
        let p1 = limit.try_acquire(2).expect("first slot");
        let p2 = limit.try_acquire(2).expect("second slot");
        assert!(limit.try_acquire(2).is_none(), "third slot must be refused");
        drop(p1);
        let p3 = limit.try_acquire(2).expect("slot freed after drop");
        drop((p2, p3));
        assert_eq!(limit.active.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn quiet_space_check_blocks_quiet_terminals_and_sessions() {
        let mut w = fibo_core::sample::every_state();
        w.edit(Edit::AddSpace(fibo_core::model::Space {
            id: "keep".into(),
            name: "Keep".into(),
            cwd: "/tmp".into(),
        }))
        .unwrap();
        let terminal = w.terminals[0].id.clone();
        let session = w.agent_sessions[0].id.clone();
        assert!(check_quiet_workspace(&w, Some(&terminal), None).is_ok());
        assert!(check_quiet_workspace(&w, None, Some(&session)).is_ok());
        w.edit(Edit::SetSpaceQuiet {
            id: "space".into(),
            quiet: true,
        })
        .unwrap();
        assert!(check_quiet_workspace(&w, Some(&terminal), None).is_err());
        assert!(check_quiet_workspace(&w, None, Some(&session)).is_err());
        assert!(checks_quiet_target("passon") && checks_quiet_target("passonstart"));
    }

    #[test]
    fn paired_device_pins_client_id_against_forged_hello() {
        let paired = Access {
            device: Some(("real-device".into(), "iPhone".into())),
            ..Access::trusted()
        };
        assert_eq!(
            client_id(&paired, &json!({ "client": "forged" })).as_deref(),
            Some("real-device")
        );
        assert_eq!(
            client_id(&Access::trusted(), &json!({ "client": "stdio-cli" })).as_deref(),
            Some("stdio-cli")
        );
    }

    #[test]
    fn closing_unknown_stream_ids_does_not_leak_registry_tombstones() {
        let streams: super::super::Streams = Default::default();
        for id in 1..1000 {
            close_stream(&streams, id);
        }
        assert!(streams.lock().unwrap().open.is_empty());

        // An in-flight opening stream DOES get a cancellation tombstone.
        streams.lock().unwrap().opening.insert(42);
        close_stream(&streams, 42);
        assert!(matches!(streams.lock().unwrap().open.get(&42), Some(None)));
    }
}
