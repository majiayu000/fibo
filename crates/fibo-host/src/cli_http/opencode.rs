//! OpenCode 2's managed local service. Its public discovery contract is the
//! private state registration, never the daemon's configuration. Only the
//! fixed session endpoints below can use this registration.
use super::{call, Answers, Asked, Endpoint, Engine, Read, Value, STANDARD};
use fibo_platform::inspect;
use serde::Deserialize;
use std::{io, path::Path};

#[derive(Deserialize)]
struct Registration {
    pid: u32,
    url: String,
    version: String,
    password: String,
}

impl Registration {
    fn port(&self) -> Option<u16> {
        if !self.version.starts_with("2.") || self.password.is_empty() || self.pid == 0 {
            return None;
        }
        self.url
            .strip_prefix("http://127.0.0.1:")?
            .parse()
            .ok()
            .filter(|p| *p != 0)
    }
}

pub(super) fn managed(api: &Answers, client: u32) -> Option<Endpoint> {
    if api.username.as_deref() != Some("opencode")
        || api.pending != "/permission"
        || api.reply != "/permission/{id}/reply"
    {
        return None;
    }
    let exe = inspect::executable(client).ok()?;
    if Path::new(&exe).file_name()? != "opencode" {
        return None;
    }
    let state = inspect::env_var(client, "XDG_STATE_HOME")
        .filter(|p| Path::new(p).is_absolute())
        .map(std::path::PathBuf::from)
        .or_else(|| Some(fibo_platform::dirs::home()?.join(".local/state")))?;
    let file = fibo_platform::fs::open_private(&state.join("opencode/service.json"))?;
    let info: Registration = serde_json::from_reader(file.take(16 * 1024)).ok()?;
    let port = info.port()?;
    if info.pid == client
        || inspect::executable(info.pid).ok()? != exe
        || !inspect::argv(info.pid)
            .ok()?
            .windows(2)
            .any(|pair| pair == ["serve", "--service"])
    {
        return None;
    }
    let sockets = inspect::tcp_sockets(&[client, info.pid]).ok()?;
    if !sockets.listening.contains(&(info.pid, port))
        || !sockets.connected.contains(&(client, port))
    {
        return None;
    }
    Some(Endpoint {
        service: Some(info.pid),
        port,
        auth: Some(format!(
            "Basic {}",
            STANDARD.encode(format!("opencode:{}", info.password))
        )),
    })
}

// Path components from both the local session index and the provider.
fn identifier(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix).is_some_and(|s| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    })
}

pub(super) fn pending(at: &Endpoint, sessions: &[String]) -> io::Result<Option<Asked>> {
    let mut found = None;
    for session in sessions {
        if !identifier(session, "ses_") {
            return Ok(None);
        }
        let path = format!("/api/session/{session}/permission");
        let response = call(at, "GET", &path, None)?;
        let Some(entries) = response["data"].as_array() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "missing permission list",
            ));
        };
        for entry in entries {
            if found.is_some() || entry["sessionID"] != *session {
                return Ok(None);
            }
            found = read(entry, session);
            if found.is_none() {
                return Ok(None);
            }
        }
    }
    Ok(found)
}

fn read(entry: &Value, session: &str) -> Option<Asked> {
    use sha2::Digest;
    let id = entry["id"].as_str().filter(|id| identifier(id, "per_"))?;
    let kind = entry["action"].as_str().filter(|s| !s.is_empty())?;
    let mut details = entry["resources"]
        .as_array()?
        .iter()
        .map(|r| r.as_str().filter(|r| !r.trim().is_empty()))
        .collect::<Option<Vec<_>>>()?;
    if let Some(command) = entry["metadata"]["command"]
        .as_str()
        .filter(|s| !s.is_empty())
    {
        if !details.contains(&command) {
            details.insert(0, command);
        }
    }
    if details.is_empty() {
        return None;
    }
    Some(Asked {
        scope: sha2::Sha256::digest(serde_json::to_vec(entry).ok()?).into(),
        id: id.to_owned(),
        session: session.to_owned(),
        kind: kind.to_owned(),
        question: details.join("\n"),
        // A v2 resource may refer to a remote location. Never resolve it
        // against the local client's worktree for a one-tap notification.
        menu_pattern: None,
        notice_path: None,
        always: String::new(),
    })
}

pub(super) fn reply(at: &Endpoint, asked: &Asked, allow: bool, always: bool) -> io::Result<()> {
    if allow && always {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a one-time decision",
        ));
    }
    let path = format!(
        "/api/session/{}/permission/{}/reply",
        asked.session, asked.id
    );
    let decision = if allow { "once" } else { "reject" };
    call(
        at,
        "POST",
        &path,
        Some(&serde_json::json!({ "decision": decision })),
    )
    .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_managed_v2_ipv4_loopback_registration_is_eligible() {
        let mut info = Registration {
            pid: 1,
            url: "http://127.0.0.1:4096".into(),
            version: "2.5.1".into(),
            password: "fixture".into(),
        };
        assert_eq!(info.port(), Some(4096));
        for url in [
            "https://127.0.0.1:4096",
            "http://localhost:4096",
            "http://127.0.0.1:4096/other",
            "http://127.0.0.1:0",
            "http://192.0.2.1:4096",
        ] {
            info.url = url.into();
            assert!(info.port().is_none());
        }
        info.url = "http://127.0.0.1:4096".into();
        info.password.clear();
        assert!(info.port().is_none());
    }
}
