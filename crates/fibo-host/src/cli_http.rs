//! Asking a CLI's own local HTTP API what it is waiting on, and answering it
//! (`fibo_core::agent_answers`). Only ever 127.0.0.1, on a port owned by the CLI or
//! by its verified local service. Plain HTTP/1.1 over a socket: two small requests are not worth a client library.
use base64::{engine::general_purpose::STANDARD, Engine};
use fibo_core::agent_answers::Answers;
use serde_json::Value;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

mod opencode;

const TIMEOUT: Duration = Duration::from_secs(3);

/// What the CLI is asking, as its API says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    /// Covers all provider parameters, even additional paths not in the label.
    pub scope: [u8; 32],
    pub id: String,
    pub session: String,
    pub question: String,
    pub kind: String,
    /// The provider's single pattern can identify the relative label in a menu.
    /// It does not grant notification actions.
    pub menu_pattern: Option<String>,
    /// A complete target short enough to show inline, when this provider gave one.
    pub notice_path: Option<String>,
    /// What 「always」 grants, in words; empty when it has no such option.
    pub always: String,
}

/// Where a CLI's API is: the port its process listens on, and its credentials.
#[derive(Clone, PartialEq, Eq)]
pub struct Endpoint {
    port: u16,
    /// A separate managed server, when the CLI itself is a client.
    service: Option<u32>,
    /// The `Authorization` header's value. Never logged.
    auth: Option<String>,
}
#[cfg(test)]
pub(crate) fn fixture_endpoint() -> Endpoint {
    Endpoint {
        port: 1,
        service: None,
        auth: Some("fixture".into()),
    }
}
/// Only use a local endpoint that belongs to this client.
pub fn endpoint(api: &Answers, pid: u32) -> Option<Endpoint> {
    let Some(port) = listening_port(pid) else {
        return opencode::managed(api, pid);
    };
    let auth = api.password_env.as_deref().and_then(|name| {
        let password = fibo_platform::inspect::env_var(pid, name).filter(|p| !p.is_empty())?;
        let user = api.username.as_deref().unwrap_or_default();
        Some(format!(
            "Basic {}",
            STANDARD.encode(format!("{user}:{password}"))
        ))
    });
    Some(Endpoint {
        port,
        auth,
        service: None,
    })
}
/// The documented permission-reply API takes a single ID and a literal "once".
/// A listening port without authenticated credentials is only a display fallback.
pub fn notification_endpoint(api: &Answers, pid: u32) -> Option<Endpoint> {
    if api.pending != "/permission"
        || api.id != "/id"
        || api.reply != "/permission/{id}/reply"
        || api.allow != serde_json::json!({"reply": "once"})
    {
        return None;
    }
    let at = endpoint(api, pid)?;
    at.auth.is_some().then_some(at)
}
/// The TCP port a process listens on on this machine, if any.
fn listening_port(pid: u32) -> Option<u16> {
    crate::recognition::LSOF_SPAWNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let found = fibo_platform::inspect::tcp_sockets(&[pid]).ok()?;
    found.listening.first().map(|(_, port)| *port)
}
/// The pending approval for this pane, when only one eligible entry identifies it.
pub fn pending_approval(
    api: &Answers,
    at: &Endpoint,
    sessions: &[String],
) -> io::Result<Option<Asked>> {
    if sessions.is_empty() {
        return Ok(None);
    }
    if at.service.is_some() {
        return opencode::pending(at, sessions);
    }
    let list = call(at, "GET", &api.pending, None)?;
    Ok(approval_for(api, &list, sessions))
}

fn approval_for(api: &Answers, list: &Value, sessions: &[String]) -> Option<Asked> {
    let mut entries = list.as_array()?.iter().filter(|entry| {
        entry["sessionID"]
            .as_str()
            .is_some_and(|session| sessions.iter().any(|s| s == session))
    });
    let entry = entries.next()?;
    if entries.next().is_some() {
        return None;
    }
    read(api, entry)
}
fn read(api: &Answers, entry: &Value) -> Option<Asked> {
    let text = |p: &str| {
        entry
            .pointer(p)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let always: Vec<&str> = api
        .always
        .as_deref()
        .and_then(|p| entry.pointer(p))
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let pattern = match entry["patterns"].as_array().map(Vec::as_slice) {
        Some([only]) => only.as_str(),
        _ => None,
    };
    use sha2::Digest;
    Some(Asked {
        scope: sha2::Sha256::digest(serde_json::to_vec(entry).ok()?).into(),
        id: text(&api.id)?.to_owned(),
        session: text("/sessionID")?.to_owned(),
        question: api.subject.iter().find_map(|p| text(p))?.to_owned(),
        kind: api
            .kind
            .as_deref()
            .and_then(text)
            .unwrap_or_default()
            .to_owned(),
        menu_pattern: pattern.map(str::to_owned),
        notice_path: pattern
            .filter(|path| entry["permission"] == "read" && safe_notice_path(path))
            .map(str::to_owned),
        always: if always.is_empty() {
            String::new()
        } else {
            format!("以后都允许 {}", always.join("、"))
        },
    })
}
// A generic permission name or the first of several targets would not show what is
// being approved. Leave those requests to the full prompt in the workbench.
fn safe_notice_path(path: &str) -> bool {
    path.split('/').all(|part| !matches!(part, "" | "." | ".."))
        && !path.contains(['*', '?', '[', ']', '\\'])
        && safe_banner_path(path)
}

fn safe_banner_path(path: &str) -> bool {
    path.chars().count() <= 96
        && path.chars().all(|ch| {
            !ch.is_control()
                && !matches!(ch, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
        })
}

/// Resolve the exact worktree-relative target returned by the same CLI instance's
/// permission API. Both calls use the instance's default route and credentials.
pub fn notice_target(at: &Endpoint, asked: &Asked) -> Option<String> {
    let path = asked.notice_path.as_deref()?;
    let id = asked.id.strip_prefix("per_")?;
    if id.is_empty() || !id.bytes().all(|ch| ch.is_ascii_alphanumeric()) {
        return None;
    }
    let instance = call(at, "GET", "/path", None).ok()?;
    let worktree = std::path::Path::new(instance["worktree"].as_str()?);
    if !worktree.is_absolute() {
        return None;
    }
    let full = worktree.join(path);
    let full = full.to_str()?;
    safe_banner_path(full).then(|| full.to_owned())
}
/// Answer the same request in the same session.
pub fn reply(
    api: &Answers,
    at: &Endpoint,
    asked: &Asked,
    allow: bool,
    always: bool,
) -> io::Result<()> {
    if at.service.is_some() {
        return opencode::reply(at, asked, allow, always);
    }
    let id = &asked.id;
    let body = match (allow, always) {
        (true, true) => &api.allow_always,
        (true, false) => &api.allow,
        (false, _) => &api.deny,
    };
    call(at, "POST", &api.reply.replace("{id}", id), Some(body)).map(|_| ())
}
fn call(at: &Endpoint, method: &str, path: &str, body: Option<&Value>) -> io::Result<Value> {
    let port = at.port;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&addr, TIMEOUT)?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let body = body.map_or_else(String::new, Value::to_string);
    // One write: a server may read the request in one go, and a socket sends what it is given.
    let auth = at
        .auth
        .as_deref()
        .map_or_else(String::new, |a| format!("Authorization: {a}\r\n"));
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth}Accept: application/json\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes())?;
    let mut raw = Vec::new();
    stream.take(1 << 22).read_to_end(&mut raw)?;
    parse_response(&raw)
}
fn parse_response(raw: &[u8]) -> io::Result<Value> {
    let bad = |what: &str| io::Error::other(format!("CLI 的接口回复不对：{what}"));
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| bad("没有头"))?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let status = head.split_whitespace().nth(1).unwrap_or_default();
    if !status.starts_with('2') {
        return Err(bad(&format!("状态 {status}")));
    }
    let chunked = head.lines().any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    let rest = &raw[split + 4..];
    let body = if chunked {
        unchunk(rest).ok_or_else(|| bad("分块"))?
    } else {
        rest.to_vec()
    };
    if body.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&body).map_err(|e| bad(&e.to_string()))
}
fn unchunk(mut rest: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let end = rest.windows(2).position(|w| w == b"\r\n")?;
        let size =
            usize::from_str_radix(std::str::from_utf8(&rest[..end]).ok()?.trim(), 16).ok()?;
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(rest.get(end + 2..end + 2 + size)?);
        rest = rest.get(end + 4 + size..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::net::TcpListener;

    fn api() -> Answers {
        serde_json::from_value(json!({
            "pending": "/permission", "id": "/id",
            "subject": ["/metadata/command", "/metadata/filepath", "/permission"],
            "kind": "/permission", "always": "/always",
            "reply": "/permission/{id}/reply",
            "allow": {"reply": "once"}, "allow_always": {"reply": "always"}, "deny": {"reply": "reject"},
        }))
        .unwrap()
    }
    #[test]
    fn matching_the_first_path_does_not_match_the_requested_scope() {
        let request = |other: &str| {
            read(
                &api(),
                &json!({
                    "id":"one","sessionID":"session","permission":"read","patterns":["a",other]
                }),
            )
            .unwrap()
        };
        let a = request("b");
        let b = request("c");
        assert_eq!(a.question, b.question);
        assert_ne!(a, b);
    }
    #[test]
    fn a_notification_only_shows_the_full_read_target_from_its_provider() {
        // OpenCode read requests use a worktree-relative pattern and empty metadata.
        let value = json!({
            "id": "per_example123", "sessionID": "ses_a", "permission": "read",
            "patterns": ["src/main.rs"], "metadata": {}, "always": ["*"]
        });
        let asked = read(&api(), &value).unwrap();
        assert_eq!(asked.notice_path.as_deref(), Some("src/main.rs"));
        let worktree = if std::path::MAIN_SEPARATOR == '\\' {
            std::path::Path::new(r"C:\repo")
        } else {
            std::path::Path::new("/repo")
        };
        let body = json!({"worktree": worktree, "directory": worktree.join("src")}).to_string();
        let reply = Box::leak(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .into_boxed_str(),
        );
        let (port, received) = serve(reply);
        let at = Endpoint {
            port,
            service: None,
            auth: Some("Basic fixture".into()),
        };
        assert_eq!(
            notice_target(&at, &asked)
                .as_deref()
                .map(std::path::Path::new),
            Some(worktree.join("src/main.rs").as_path())
        );
        let received = received.join().unwrap();
        assert!(received.starts_with("GET /path HTTP/1.1"));
        assert!(received.contains("Authorization: Basic fixture"));
        for patterns in [
            json!(["src/main.rs", "src/other.rs"]),
            json!(["../secret"]),
            json!(["/somewhere/else"]),
            json!(["src/*"]),
            json!(["./src/main.rs"]),
            json!(["src\u{202e}main.rs"]),
        ] {
            let mut unsafe_to_show = value.clone();
            unsafe_to_show["patterns"] = patterns;
            assert!(read(&api(), &unsafe_to_show).unwrap().notice_path.is_none());
        }
        let mut unsafe_to_show = value;
        unsafe_to_show["permission"] = json!("external_directory");
        let other = read(&api(), &unsafe_to_show).unwrap();
        assert_eq!(other.menu_pattern.as_deref(), Some("src/main.rs"));
        assert!(other.notice_path.is_none());
    }
    /// A one-request server; what it was sent comes back through the handle.
    fn serve(reply: &'static str) -> (u16, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0; 4096];
            let n = s.read(&mut buf).unwrap();
            s.write_all(reply.as_bytes()).unwrap();
            String::from_utf8_lossy(&buf[..n]).into_owned()
        });
        (port, handle)
    }
    /// Shaped as OpenCode 1.19.5's `/permission` answered, 2026-11-07.
    #[test]
    fn what_a_cli_asks_comes_from_the_declared_fields() {
        let body = r#"[{"id":"per_other","sessionID":"ses_other","permission":"bash","metadata":{"command":"echo other"}},{"id":"per_1","sessionID":"ses_current","permission":"bash","metadata":{"command":"sleep 3"},"always":["sleep *","echo *"]}]"#;
        let reply: &'static str = Box::leak(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .into_boxed_str(),
        );
        let (port, sent) = serve(reply);
        let asked = pending_approval(
            &api(),
            &Endpoint {
                port,
                auth: None,
                service: None,
            },
            &["ses_current".into()],
        )
        .unwrap()
        .unwrap();
        assert_eq!(asked.id, "per_1");
        assert_eq!(asked.session, "ses_current");
        assert_eq!(asked.question, "sleep 3");
        assert_eq!(asked.kind, "bash");
        assert_eq!(asked.always, "以后都允许 sleep *、echo *");
        assert!(sent.join().unwrap().starts_with("GET /permission HTTP/1.1"));
    }
    #[test]
    fn nothing_asked_is_none_and_a_chunked_reply_reads() {
        let (port, _) =
            serve("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n[]\r\n0\r\n\r\n");
        assert_eq!(
            pending_approval(
                &api(),
                &Endpoint {
                    port,
                    auth: None,
                    service: None
                },
                &["ses_current".into()]
            )
            .unwrap(),
            None
        );
    }
    #[test]
    fn approvals_without_the_requested_session_are_ignored() {
        let body = r#"[{"id":"per_other","sessionID":"ses_other","permission":"read"},{"id":"per_unknown","permission":"read"}]"#;
        let reply = Box::leak(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .into_boxed_str(),
        );
        let (port, _) = serve(reply);
        let at = Endpoint {
            port,
            auth: None,
            service: None,
        };
        assert_eq!(pending_approval(&api(), &at, &[]).unwrap(), None);
        assert_eq!(
            pending_approval(&api(), &at, &["ses_current".into()]).unwrap(),
            None
        );
    }

    #[test]
    fn multiple_eligible_prompts_leave_the_terminal_as_the_source() {
        let scopes = ["ses_parent".into(), "ses_child".into()];
        let child = json!({ "id": "per_child", "sessionID": "ses_child", "permission": "read" });
        let unrelated =
            json!({ "id": "per_other", "sessionID": "ses_other", "permission": "read" });
        let list = json!([unrelated, child]);
        assert_eq!(
            approval_for(&api(), &list, &scopes).unwrap().session,
            "ses_child"
        );
        let parent = json!({ "id": "per_parent", "sessionID": "ses_parent", "permission": "read" });
        let list = json!([parent, child]);
        assert_eq!(approval_for(&api(), &list, &scopes), None);
    }

    /// Refusing must not be sent as allowing, whatever else is passed.
    #[test]
    fn each_answer_posts_its_own_body() {
        for (allow, always, want) in [
            (true, false, r#"{"reply":"once"}"#),
            (true, true, r#"{"reply":"always"}"#),
            (false, true, r#"{"reply":"reject"}"#),
        ] {
            let (port, sent) = serve("HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ntrue");
            reply(
                &api(),
                &Endpoint {
                    port,
                    auth: None,
                    service: None,
                },
                &read(
                    &api(),
                    &json!({"id":"per_1","sessionID":"ses_a","permission":"read"}),
                )
                .unwrap(),
                allow,
                always,
            )
            .unwrap();
            let sent = sent.join().unwrap();
            assert!(
                sent.starts_with("POST /permission/per_1/reply HTTP/1.1"),
                "{sent}"
            );
            assert!(sent.ends_with(want), "{sent}");
        }
    }
    /// The password goes in the header, and only there.
    #[test]
    fn credentials_go_in_the_header() {
        let (port, sent) = serve("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n[]");
        let at = Endpoint {
            port,
            service: None,
            auth: Some("Basic b3BlbmNvZGU6cA==".into()),
        };
        pending_approval(&api(), &at, &["ses_current".into()]).unwrap();
        assert!(sent
            .join()
            .unwrap()
            .contains("Authorization: Basic b3BlbmNvZGU6cA==\r\n"));
    }
    #[test]
    fn a_refusal_from_the_api_is_an_error() {
        let (port, _) = serve("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        assert!(reply(
            &api(),
            &Endpoint {
                port,
                auth: None,
                service: None
            },
            &read(
                &api(),
                &json!({"id":"gone","sessionID":"ses_a","permission":"read"})
            )
            .unwrap(),
            true,
            false
        )
        .is_err());
    }
    #[test]
    fn managed_permissions_are_read_and_answered_by_session_and_request() {
        let body = json!({"data": [{
            "sessionID": "ses_active", "id": "per_first", "action": "shell",
            "resources": ["echo one", "echo two"], "save": ["echo *"],
            "metadata": {"command": "echo one && echo two"}
        }]})
        .to_string();
        let (port, received) = serve(Box::leak(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .into_boxed_str(),
        ));
        let mut endpoint = Endpoint {
            port,
            service: Some(42),
            auth: None,
        };
        let ask = pending_approval(&api(), &endpoint, &["ses_active".into()])
            .unwrap()
            .unwrap();
        assert!(received
            .join()
            .unwrap()
            .starts_with("GET /api/session/ses_active/permission HTTP/1.1"));
        assert_eq!(ask.question, "echo one && echo two\necho one\necho two");
        assert_eq!(ask.kind, "shell");
        assert!(ask.always.is_empty());
        assert!(ask.notice_path.is_none());
        assert!(reply(&api(), &endpoint, &ask, true, true).is_err());
        for (allow, expected) in [(true, "once"), (false, "reject")] {
            let (port, received) = serve("HTTP/1.1 204 No Content\r\n\r\n");
            endpoint.port = port;
            reply(&api(), &endpoint, &ask, allow, false).unwrap();
            let sent = received.join().unwrap();
            assert!(sent
                .starts_with("POST /api/session/ses_active/permission/per_first/reply HTTP/1.1"));
            assert_eq!(
                sent.split_once("\r\n\r\n").unwrap().1,
                json!({"decision":expected}).to_string()
            );
        }
    }

    #[test]
    fn a_shared_service_must_identify_one_complete_request_for_this_session() {
        let a =
            json!({"sessionID":"ses_a","id":"per_first","action":"read","resources":["lib.rs"]});
        for data in [
            json!([]),
            json!([a, a]),
            json!([{"sessionID":"ses_other", "id":"per_a","action":"read","resources":["lib.rs"]}]),
            json!([{"sessionID":"ses_a","id":"per_1/other","action":"read","resources":["lib.rs"]}]),
            json!([{"sessionID":"ses_a","id":"per_1","action":"read","resources":[]}]),
        ] {
            let body = json!({"data":data}).to_string();
            let (port, received) = serve(Box::leak(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .into_boxed_str(),
            ));
            let endpoint = Endpoint {
                port,
                service: Some(42),
                auth: None,
            };
            assert!(pending_approval(&api(), &endpoint, &["ses_a".into()])
                .unwrap()
                .is_none());
            received.join().unwrap();
        }
    }
}
