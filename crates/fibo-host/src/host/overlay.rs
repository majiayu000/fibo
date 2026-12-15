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

    /// Dismiss the observed prompt before releasing the lock. Later I/O may
    /// update that exact log wait, but can never clear another screen.
    fn take_answer(&mut self, terminal: &str, started: Instant) -> io::Result<Option<Answer>> {
        if self
            .waits
            .get(terminal)
            .is_some_and(|wait| wait.changed > started)
        {
            return Ok(None);
        }
        let at = fibo_core::content::now().saturating_sub(started.elapsed().as_secs());
        self.dismiss_wait(terminal)?;
        let Some(session) = self
            .workspace
            .current_agent(terminal)
            .filter(|s| !s.transcript.is_empty())
        else {
            return Ok(None);
        };
        let Some(card) = self.workspace.content.get(&session.id).filter(|c| {
            c.waits_for_answer()
                && self
                    .waits
                    .get(terminal)
                    .is_none_or(|w| w.logged == Some(c.waiting_episode))
        }) else {
            return Ok(None);
        };
        Ok(Some(Answer {
            session: session.clone(),
            card: Arc::clone(card),
            at,
        }))
    }

    pub(super) fn answer_screen_wait(
        &mut self,
        terminal: &str,
        started: Instant,
    ) -> io::Result<()> {
        if let Some(answer) = self.take_answer(terminal, started)? {
            if answer.record(&self.index)? {
                answer.publish(self, terminal)?;
            }
        }
        Ok(())
    }
}

struct Answer {
    session: AgentSession,
    card: Arc<Content>,
    at: u64,
}

impl Answer {
    fn record(&self, index: &crate::log_index::Index) -> io::Result<bool> {
        let s = &self.session;
        index.answered(
            s.runtime,
            &s.cli_session_id,
            &s.transcript,
            &self.card,
            self.at,
        )
    }

    /// Preserve all newer observations. The index will supply the timestamp
    /// during normal refresh if the card has already moved on.
    fn publish(self, host: &mut Host, terminal: &str) -> io::Result<()> {
        let id = &self.session.id;
        if !host
            .workspace
            .current_agent(terminal)
            .is_some_and(|s| s.id == *id && s.transcript == self.session.transcript)
            || !host
                .workspace
                .content
                .get(id)
                .is_some_and(|c| Arc::ptr_eq(c, &self.card))
        {
            return Ok(());
        }
        let mut next = host.workspace.clone();
        if let Some(c) = next.content.get_mut(id) {
            Arc::make_mut(c).answer(self.at);
        }
        host.commit(next)
    }
}

/// An attached terminal can keep draining the PTY while the index is busy.
pub(super) fn answer_screen_wait(
    shared: &Shared,
    terminal: &str,
    started: Instant,
) -> io::Result<()> {
    let (answer, forker) = {
        let mut host = lock(shared)?;
        let Some(answer) = host.take_answer(terminal, started)? else {
            return Ok(());
        };
        (answer, host.index.forker()?)
    };
    if answer.record(&forker.open()?)? {
        answer.publish(&mut *lock(shared)?, terminal)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "overlay_tests.rs"]
mod tests;
