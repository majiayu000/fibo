//! Pure in-memory live overlay revision advances and off-lock answer recording.
use super::*;

impl Host {
    /// Advances `workspace.revision` for live observations overlaid only in `snapshot()`
    /// (`screen_waits`, `title_busy`, `screen_busy`, `terminal_reports`) without cloning
    /// `Workspace` or opening a SQLite write transaction.
    ///
    /// Monotonicity invariant: the next persisted `commit_applying` derives its revision
    /// from `self.workspace.revision + 1` and writes that value to SQLite `meta.revision`.
    /// Across restarts or `--takeover`, clients reset revision tracking per host `instance`.
    /// Unlike `commit_applying`, this does not clear `workspace_write_error`, because no
    /// SQLite write happened here.
    pub(super) fn bump_overlay_revision(&mut self) -> io::Result<()> {
        self.workspace.revision += 1;
        let hooked = !fibo_core::hook::all().is_empty();
        let reporting = !self.report_back.is_empty();
        if hooked || !self.event_subscribers.is_empty() || reporting {
            let after = self.snapshot();
            if hooked {
                self.hooks.observe(&after);
            }
            if !self.event_subscribers.is_empty() {
                let notices = self.events.changes(&after);
                self.send_events(notices);
            }
            if reporting {
                self.deliver_reports(&after);
            }
        }
        if let Some(tx) = &self.deadlines {
            let _ = tx.try_send(());
        }
        self.shell_watch.poke();
        self.publish_status()
    }

    /// The user answered the prompt on this terminal: it no longer waits on them.
    pub(super) fn answer_screen_wait(&mut self, terminal: &str) -> io::Result<()> {
        self.screen_answered
            .insert(terminal.into(), std::time::Instant::now());
        self.http_asks.remove(terminal);
        self.note_answer(terminal)?;
        self.set_screen_wait(terminal, None)
    }

    /// A conversation waiting on the user learns when they answered, so its turn clock
    /// leaves out only the wait and not the work after it (`Waited::answered`).
    pub(super) fn note_answer(&mut self, terminal: &str) -> io::Result<()> {
        let Some(s) = self.workspace.current_agent(terminal).cloned() else {
            return Ok(());
        };
        let open = (self.workspace.content.get(&s.id)).is_some_and(|c| c.waits_for_answer());
        if !open || s.transcript.is_empty() {
            return Ok(());
        }
        let cli = &s.cli_session_id;
        let log = &s.transcript;
        self.index.answered(s.runtime, cli, log)?;
        let Some(card) = self.index.card_for(s.runtime, cli, log)? else {
            return Ok(());
        };
        let mut next = self.workspace.clone();
        next.content.insert(s.id, std::sync::Arc::new(card));
        self.commit(next)
    }
}

/// Same as `Host::answer_screen_wait`, but runs the index update (`answered` + `card_for`)
/// on an independent forked connection outside the global `Host` lock.
pub(super) fn answer_screen_wait(shared: &Shared, terminal: &str) -> io::Result<()> {
    let pending = {
        let mut host = lock(shared)?;
        host.screen_answered
            .insert(terminal.into(), std::time::Instant::now());
        host.http_asks.remove(terminal);
        let candidate = host
            .workspace
            .current_agent(terminal)
            .filter(|s| {
                !s.transcript.is_empty()
                    && host
                        .workspace
                        .content
                        .get(&s.id)
                        .is_some_and(|c| c.waits_for_answer())
            })
            .map(|s| {
                (
                    s.id.clone(),
                    s.runtime,
                    s.cli_session_id.clone(),
                    s.transcript.clone(),
                )
            });
        match candidate {
            Some((id, runtime, cli, log)) => Some((id, runtime, cli, log, host.index.forker()?)),
            None => {
                host.set_screen_wait(terminal, None)?;
                return Ok(());
            }
        }
    };
    let Some((id, runtime, cli, log, forker)) = pending else {
        return Ok(());
    };
    let index = forker.open()?;
    index.answered(runtime, &cli, &log)?;
    let card = index.card_for(runtime, &cli, &log)?;
    let mut host = lock(shared)?;
    if let Some(card) = card {
        let still_same = host
            .workspace
            .agent_sessions
            .iter()
            .any(|s| s.id == id && s.transcript == log);
        if still_same {
            let mut next = host.workspace.clone();
            next.content.insert(id, std::sync::Arc::new(card));
            host.commit(next)?;
        }
    }
    host.set_screen_wait(terminal, None)
}

#[cfg(test)]
#[path = "overlay_tests.rs"]
mod tests;
