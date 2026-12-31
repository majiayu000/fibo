//! `fibo events`, `list` and `read`: what the host and its terminals show now.
use super::*;

/// Event subscription: the state now, then one line per change until the host
/// goes away or the reader stops reading.
pub(super) fn events(a: Args) -> io::Result<()> {
    let mut stream = fibo_platform::local::Stream::connect(&a.socket)?;
    fibo_core::protocol::send(&mut stream, CONTROL, &Request::Hello { major: MAJOR })?;
    match receive::<Reply>(&mut stream)? {
        Reply::Hello { major: MAJOR, .. } => (),
        r => return Err(io::Error::other(format!("handshake: {r:?}"))),
    }
    fibo_core::protocol::send(&mut stream, CONTROL, &Request::Subscribe)?;
    let json = a.has("json");
    // Tab titles by terminal id, read again only for a terminal not seen yet: a starting terminal's notice has none.
    let mut tabs: std::collections::HashMap<String, String> = Default::default();
    loop {
        let notices = match receive::<Reply>(&mut stream)? {
            Reply::Events(n) => n,
            Reply::Error(e) => return Err(io::Error::other(e)),
            other => return Err(io::Error::other(format!("unexpected reply: {other:?}"))),
        };
        for n in notices {
            if json {
                println!("{}", serde_json::to_string(&n).map_err(io::Error::other)?);
                continue;
            }
            let id = n.terminal.as_deref().unwrap_or("");
            if !id.is_empty() && !tabs.contains_key(id) {
                // One read fills every terminal, so the opening snapshot costs one.
                if let Ok(w) = workspace(&a.socket) {
                    for t in &w.terminals {
                        tabs.insert(t.id.clone(), tab_title(&w, &t.id));
                    }
                }
                tabs.entry(id.to_owned()).or_default();
            }
            let tab = tabs.get(id).map_or("", String::as_str);
            println!("{}", super::events_text::line(&n, tab));
        }
    }
}
type Row<'a> = (
    &'a Terminal,
    Option<&'a AgentSession>,
    Option<Status>,
    bool,
    String,
);
fn list_rows(w: &Workspace) -> Vec<Row<'_>> {
    let at = fibo_core::content::now();
    w.terminals
        .iter()
        .filter(|t| t.state == ProcessState::Running)
        .map(|t| {
            let s = w.current_agent(&t.id);
            let status = s.map(|s| status::of(w, s, at));
            let needs_you = s.is_some_and(|s| w.needs_you(s, at));
            (t, s, status, needs_you, tab_title(w, &t.id))
        })
        .collect()
}
/// `fibo list --json`: every field read from its one owner in core.
pub(super) fn list_json(w: &Workspace) -> Vec<serde_json::Value> {
    list_rows(w)
        .into_iter()
        .map(|(t, s, status, needs_you, tab)| {
            let seen = s
                .filter(|s| w.current_turn(&s.id).is_some())
                .map(|s| w.turn_seen(&s.id));
            serde_json::json!({
                "id": t.id, "cwd": w.terminal_cwd(t), "tab": tab,
                "agent": s.map(|s| agent_label(s.runtime)),
                "phase": status.map_or("-", |st| st.phase().key()),
                "status": status.map(Status::key),
                "status_label": status.map(Status::label),
                "needs_you": needs_you,
                "turn_seen": seen,
                "title": s.map(|s| w.session_title(s)),
                "session": s.map(|s| &s.cli_session_id),
            })
        })
        .collect()
}
/// `fibo list`'s rows for people: a conversation by its own name, a bare shell by its tab's.
pub(super) fn list_lines(w: &Workspace) -> Vec<super::list_text::Line> {
    list_rows(w)
        .into_iter()
        .map(|(t, s, status, needs_you, tab)| super::list_text::Line {
            id: t.id.clone(),
            agent: s.map(|s| agent_label(s.runtime)),
            status,
            needs_you,
            // The conversation's own name, as the window, the phone and --json say it; a tab
            // holds several, and its name made two rows read the same (2026-11-17).
            title: s.map_or(tab, |s| w.session_title(s)),
            cwd: w.terminal_cwd(t).to_string(),
        })
        .collect()
}
pub(super) fn list(a: Args) -> io::Result<()> {
    let w = workspace(&a.socket)?;
    if a.has("json") {
        let json = list_json(&w);
        println!(
            "{}",
            serde_json::to_string_pretty(&json).map_err(io::Error::other)?
        );
        return Ok(());
    }
    let lines = list_lines(&w);
    let home = fibo_platform::dirs::home()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_default();
    let color = {
        use std::io::IsTerminal;
        std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
    };
    print!("{}", super::list_text::render(lines, &home, color));
    Ok(())
}
pub(super) fn read(a: Args) -> io::Result<()> {
    let w = workspace(&a.socket)?;
    let id = resolve(&w, a.arg(0, t!("终端"))?)?;
    let rows = a.number("lines", 50)? as usize;
    match rpc(
        &a.socket,
        &Request::ReadScreen {
            id,
            rows: rows + 200,
        },
    )? {
        Reply::Text(text) => {
            // The screen's empty rows below the cursor say nothing.
            let lines: Vec<_> = text.trim_end().lines().collect();
            println!("{}", lines[lines.len().saturating_sub(rows)..].join("\n"));
            Ok(())
        }
        other => Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_attention_matches_scope() {
        let mut w = fibo_core::sample::every_state();
        let cases = ["waiting", "deferred", "hidden"];
        w.agent_sessions.retain(|s| cases.contains(&s.id.as_str()));
        w.terminals
            .retain(|t| cases.iter().any(|case| t.id == format!("pty-{case}")));
        w.terminals.reverse();
        let list = |w: &Workspace| super::super::list_text::render(list_lines(w), "", false);
        let header = |n| {
            format!(
                "3 个终端 · {} {n} · {} 0",
                status::needs_you_word(),
                Status::Running.label()
            )
        };
        let out = list(&w);
        assert!(out.starts_with(&header(1)), "{out}");
        let rows = list_json(&w);
        assert_eq!(rows.len(), 3);
        for row in rows {
            assert_eq!(row["status"], "waiting");
            assert_eq!(row["needs_you"], row["id"] == "pty-waiting");
        }
        assert!(
            out.lines().nth(1).unwrap().ends_with("pty-waiting"),
            "{out}"
        );
        w.quiet_spaces.insert("space".into());
        let quiet = list(&w);
        assert!(quiet.starts_with(&header(0)), "{quiet}");
        assert!(list_json(&w).iter().all(|r| r["needs_you"] == false));
    }

    #[test]
    fn a_turn_shown_in_a_window_can_still_need_review() {
        let mut w = fibo_core::sample::every_state();
        let review = |w: &Workspace| {
            list_json(w)
                .into_iter()
                .find(|row| row["id"] == "pty-review")
                .unwrap()
        };
        let set_turn = |w: &mut Workspace, key: &str| {
            std::sync::Arc::make_mut(w.content.get_mut("review").unwrap()).turn_key = key.into();
        };
        set_turn(&mut w, "");
        assert_eq!(review(&w).get("turn_seen"), Some(&serde_json::Value::Null));
        set_turn(&mut w, "one");
        w.seen_turns.insert("review".into(), "one".into());
        let row = review(&w);
        assert_eq!(row["turn_seen"], true);
        assert_eq!(row["needs_you"], true);
        set_turn(&mut w, "two");
        assert_eq!(review(&w)["turn_seen"], false);
    }
}
