//! `claude attach <id|name>`: a terminal showing a session Claude Code's background daemon
//! runs. The attaching process writes no log and registers no session of its own; its
//! command line is the only thing that says what the terminal shows.
use serde_json::Value;
use std::{collections::HashMap, io, path::Path, sync::Mutex};

/// What `attach` names on a command line: the short id `claude --bg` printed, a full id, or
/// the session's name.
pub(crate) fn target(args: &[String]) -> Option<&str> {
    let mut args = args.iter().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--" {
            return None;
        }
        if arg.starts_with('-') {
            continue;
        }
        // The first word that is not a flag is a subcommand or a prompt.
        if arg != "attach" {
            return None;
        }
        return args.find(|a| !a.starts_with('-')).map(String::as_str);
    }
    None
}

/// The session `target` names among the daemon's sessions (`claude agents --json`).
pub(crate) fn resolve(target: &str, rows: &[Value]) -> Option<String> {
    let id = |r: &Value| r["sessionId"].as_str().map(str::to_owned);
    let background = || rows.iter().filter(|r| r["kind"] == "background");
    let mut by_id = background().filter(|r| {
        r["id"] == target
            || r["sessionId"] == target
            || (target.len() >= 8
                && r["sessionId"]
                    .as_str()
                    .is_some_and(|s| s.starts_with(target)))
    });
    if let Some(row) = by_id.next() {
        return by_id.next().is_none().then(|| id(row)).flatten();
    }
    let mut named = background().filter(|r| r["name"] == target);
    let row = named.next()?;
    named.next().is_none().then(|| id(row)).flatten()
}

/// Asked once per process: its command line cannot change, and asking runs `claude`.
type Seen = HashMap<(u32, String), Option<String>>;
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

pub(crate) fn session(pid: u32, args: &[String]) -> Option<String> {
    let target = target(args)?.to_owned();
    let key = (pid, target.clone());
    if let Some(known) = SEEN.lock().ok()?.get_or_insert_with(HashMap::new).get(&key) {
        return known.clone();
    }
    let program = crate::official::claude_program(pid).ok()?;
    // Not remembered when asking failed: the next look tries again.
    let rows = crate::official::rows(&program).ok()?;
    let found = resolve(&target, &rows);
    SEEN.lock()
        .ok()?
        .get_or_insert_with(HashMap::new)
        .insert(key, found.clone());
    found
}

/// The daemon's live sessions, asked when `<claude home>/sessions` (one `<pid>.json` per
/// live session) changed. The executable of any live Claude is asked, as `official` does;
/// none live, none asked.
pub(crate) fn jobs(registry: &Path) -> io::Result<Vec<(String, String, Option<u32>)>> {
    let program = match std::env::var("MOORING_CLAUDE_AGENTS") {
        Ok(program) => program,
        Err(_) => match registered_program(std::fs::read_dir(registry)?)? {
            Some(program) => program,
            None => return Ok(vec![]),
        },
    };
    Ok(background(&crate::official::rows(&program)?))
}

/// The watcher has already found files. A read error here can mean the registry changed
/// during the query. A different live process can still supply an executable.
fn registered_program(
    entries: impl Iterator<Item = io::Result<std::fs::DirEntry>>,
) -> io::Result<Option<String>> {
    let mut result = Ok(None);
    for entry in entries {
        let name = entry?.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|n| n.strip_suffix(".json")?.parse::<u32>().ok())
        else {
            continue;
        };
        if fibo_platform::process::exists(pid as i32) {
            match crate::official::claude_program(pid) {
                Ok(program) => return Ok(Some(program)),
                Err(e) => result = Err(e),
            }
        }
    }
    result
}

/// The background rows of `claude agents --json` that name an id to attach to.
pub(crate) fn background(rows: &[Value]) -> Vec<(String, String, Option<u32>)> {
    (rows.iter())
        .filter(|r| r["kind"] == "background")
        .filter_map(|r| {
            let session = r["sessionId"].as_str()?.to_owned();
            let id = r["id"].as_str().filter(|id| !id.is_empty())?.to_owned();
            let pid = r["pid"].as_u64().and_then(|p| u32::try_from(p).ok());
            Some((session, id, pid))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_unreadable_registry_entry_is_not_evidence_that_no_process_is_live() {
        assert!(registered_program(std::iter::empty()).unwrap().is_none());
        let denied = io::ErrorKind::PermissionDenied;
        let entries = std::iter::once(Err(io::Error::from(denied)));
        assert_eq!(registered_program(entries).unwrap_err().kind(), denied);
    }

    #[test]
    fn only_background_rows_with_an_attach_id_are_jobs() {
        let rows = [
            json!({"pid": 1, "kind": "interactive", "sessionId": "a"}),
            json!({"pid": 2, "id": "bada319d", "kind": "background", "sessionId": "bada319d-a370"}),
            json!({"pid": 3, "kind": "background", "sessionId": "c"}),
        ];
        assert_eq!(
            background(&rows),
            vec![("bada319d-a370".into(), "bada319d".into(), Some(2))]
        );
    }
    use super::*;
    use serde_json::json;
    fn argv(s: &str) -> Vec<String> {
        s.split(' ').map(str::to_owned).collect()
    }
    #[test]
    fn attach_names_its_target_and_nothing_else_does() {
        assert_eq!(
            target(&argv(
                "claude --dangerously-skip-permissions attach dfcbe7af"
            )),
            Some("dfcbe7af")
        );
        assert_eq!(target(&argv("claude attach")), None);
        assert_eq!(target(&argv("claude agents")), None);
        assert_eq!(target(&argv("claude --resume x")), None);
        // A prompt is one argument, whatever words it holds.
        assert_eq!(target(&["claude".into(), "attach dfcbe7af".into()]), None);
    }
    #[test]
    fn a_short_id_full_id_or_unique_name_resolves_among_background_sessions() {
        let rows = vec![
            json!({"kind":"interactive","sessionId":"aaaa1111-0000-4000-8000-000000000000","name":"same"}),
            json!({"kind":"background","id":"dfcbe7af","sessionId":"dfcbe7af-1cdd-4011-98f5-0ab47d29c0b1","name":"reply ok test"}),
            json!({"kind":"background","id":"bada319d","sessionId":"bada319d-a370-4338-9947-c2186e0613b5","name":"twice"}),
            json!({"kind":"background","id":"0b0b0b0b","sessionId":"0b0b0b0b-a370-4338-9947-c2186e0613b5","name":"twice"}),
        ];
        let full = "dfcbe7af-1cdd-4011-98f5-0ab47d29c0b1";
        assert_eq!(resolve("dfcbe7af", &rows).as_deref(), Some(full));
        assert_eq!(resolve(full, &rows).as_deref(), Some(full));
        assert_eq!(resolve("reply ok test", &rows).as_deref(), Some(full));
        assert_eq!(resolve("twice", &rows), None, "two sessions share the name");
        assert_eq!(
            resolve("same", &rows),
            None,
            "only background sessions attach"
        );
        assert_eq!(resolve("dfcb", &rows), None, "too short to be an id");
    }
}

#[cfg(test)]
mod env_tests {
    /// Claude Code's daemon keeps the environment of the terminal that started it (12-03:
    /// every background session named `52082-…-8`), so its sessions' hooks and `fibo`
    /// commands must not take that terminal for theirs.
    #[test]
    fn a_background_session_does_not_name_the_terminal_its_daemon_came_from() {
        let env = |set: &'static [(&str, &str)]| {
            move |name: &str| match name {
                "MOORING_TERMINAL" => Some("52082-1796120813276338000-8".to_owned()),
                _ => (set.iter().find(|(n, _)| *n == name)).map(|(_, v)| (*v).to_owned()),
            }
        };
        for background in [
            &[("CLAUDE_CODE_SESSION_KIND", "bg")][..],
            // 2.1.358, 12-29: what a `--bg` session's hook really got.
            &[
                ("CLAUDE_JOB_DIR", "/Users/u/.claude/jobs/fdec6a78"),
                ("CLAUDE_CODE_SESSION_ATTENDED", "0"),
            ],
        ] {
            assert_eq!(crate::agents::terminal_in(env(background)), None);
        }
        // A session in the terminal, and its `claude -p`.
        for own in [
            &[][..],
            &[("CLAUDE_CODE_SESSION_ATTENDED", "1")],
            &[("CLAUDE_CODE_SESSION_ATTENDED", "0")],
        ] {
            assert_eq!(
                crate::agents::terminal_in(env(own)).as_deref(),
                Some("52082-1796120813276338000-8")
            );
        }
    }
}
