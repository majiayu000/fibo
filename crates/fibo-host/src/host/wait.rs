//! One event across screen, OSC and log observations. Only observations may
//! create one. Reading a snapshot or reconnecting never advances the wait.
use super::*;
use crate::screen_rules::Explained;
use fibo_core::hook::Event;

pub(super) struct Wait {
    pub session: String,
    pub key: String,
    /// Only this log episode can be timed by an input on the live prompt.
    pub logged: Option<u32>,
    /// When the meaning of an answer last changed, before any off-lock I/O.
    pub changed: Instant,
    /// First input hides the screen prompt. An arrow may redraw that same prompt.
    hidden: Option<String>,
}

impl Wait {
    fn new(session: &str, log: Option<&Content>) -> Self {
        let log = log.filter(|c| c.waits_for_answer());
        Self {
            session: session.into(),
            key: log
                .map(|c| c.event_key(Event::Waiting))
                .unwrap_or_else(|| format!("waiting:{}", uuid::Uuid::new_v4())),
            logged: log.map(|c| c.waiting_episode),
            changed: Instant::now(),
            hidden: None,
        }
    }
}

impl Host {
    pub(super) fn handoff_wait(&self, terminal: &str) -> Option<HandedWait> {
        let wait = self.waits.get(terminal)?;
        let target = self.approval_target(terminal)?;
        (target.session == wait.session).then(|| HandedWait {
            target,
            key: wait.key.clone(),
            logged: wait.logged,
        })
    }

    pub(super) fn restore_wait(&mut self, terminal: &str, handed: HandedWait) {
        if self.approval_target(terminal).as_ref() != Some(&handed.target) {
            return;
        }
        if handed.logged.is_some_and(|episode| {
            self.workspace
                .content
                .get(&handed.target.session)
                .is_none_or(|c| c.active_wait() != Some(episode))
        }) {
            return;
        }
        self.waits.insert(
            terminal.into(),
            Wait {
                session: handed.target.session,
                key: handed.key,
                logged: handed.logged,
                changed: Instant::now(),
                hidden: None,
            },
        );
    }

    fn observe_wait(&mut self, terminal: &str, replace: bool) {
        let Some(s) = self.workspace.current_agent(terminal) else {
            return;
        };
        if replace || !self.waits.contains_key(terminal) {
            let log = self.workspace.content.get(&s.id).map(Arc::as_ref);
            self.waits
                .insert(terminal.into(), Wait::new(&s.id, log.filter(|_| !replace)));
        }
    }

    pub(super) fn program_wait(&mut self, terminal: &str, resuming: bool) {
        match self
            .recognition
            .terminal_reports
            .get(terminal)
            .map(|r| r.state.as_str())
        {
            Some("blocked") => {
                self.observe_wait(terminal, resuming && !self.waits.contains_key(terminal))
            }
            Some(_) => {
                self.waits.remove(terminal);
            }
            None if !self.log_waiting(terminal)
                && !self
                    .screen_waits
                    .get(terminal)
                    .is_some_and(Explained::waiting) =>
            {
                self.waits.remove(terminal);
            }
            None => (),
        }
    }

    fn log_waiting(&self, terminal: &str) -> bool {
        self.waits.get(terminal).is_some_and(|w| {
            self.workspace
                .content
                .get(&w.session)
                .is_some_and(|c| c.waits_for_answer() && Some(c.waiting_episode) == w.logged)
        })
    }

    /// Only current sessions whose parser card changed need reconciling.
    /// The first log record of a live-only wait inherits its event. A later
    /// episode gets a new identity even if no quiet screen was observed.
    pub(super) fn log_waits(&mut self, next: &Workspace, current: &HashMap<&str, &AgentSession>) {
        for (&terminal, session) in current {
            let id = &session.id;
            let Some(after) = next.content.get(id) else {
                self.waits.remove(terminal);
                continue;
            };
            if let Some(before) = self.workspace.content.get(id) {
                if Arc::ptr_eq(before, after) {
                    continue;
                }
                let new_turn = !before.turn_key.is_empty() && before.turn_key != after.turn_key;
                let new_wait = before.waiting_episode != after.waiting_episode;
                let ended = after.active_wait().is_none() && before.active_wait().is_some();
                let confirmed = self.waits.get(terminal).is_some_and(|w| w.logged.is_some());
                if new_turn
                    || (confirmed && (new_wait || ended))
                    || after.waiting_episode > before.waiting_episode.saturating_add(1)
                {
                    self.waits.remove(terminal);
                }
            }
            if after.waits_for_answer() {
                let wait = self
                    .waits
                    .entry(terminal.into())
                    .or_insert_with(|| Wait::new(id, Some(after)));
                if self
                    .workspace
                    .content
                    .get(id)
                    .is_none_or(|before| before.active_wait() != after.active_wait())
                {
                    wait.logged = Some(after.waiting_episode);
                }
            }
        }
    }

    pub(super) fn set_screen_wait(
        &mut self,
        terminal: &str,
        seen: Option<Explained>,
    ) -> io::Result<()> {
        let before = self.screen_waits.get(terminal).filter(|e| e.waiting());
        let asking = seen.as_ref().filter(|e| e.waiting());
        let changed = before != asking;
        let hidden = self.waits.get_mut(terminal).and_then(|w| w.hidden.take());
        if let Some(question) = before
            .and_then(Explained::question)
            .filter(|_| asking.is_none())
        {
            wait_log::ended(terminal, question);
        }
        if let Some(prompt) = asking {
            let next_question = hidden
                .as_deref()
                .or_else(|| before.and_then(Explained::question))
                .is_some_and(|previous| Some(previous) != prompt.question());
            self.observe_wait(terminal, next_question);
            if changed {
                if let Some(wait) = self.waits.get_mut(terminal) {
                    wait.changed = Instant::now();
                }
            }
        } else if !self.log_waiting(terminal)
            && !self
                .recognition
                .terminal_reports
                .get(terminal)
                .is_some_and(|r| r.state == "blocked")
        {
            self.waits.remove(terminal);
        }
        match seen {
            Some(e) => self.screen_waits.insert(terminal.into(), e),
            None => self.screen_waits.remove(terminal),
        };
        if changed {
            self.bump_overlay_revision()?;
        }
        Ok(())
    }

    /// Hide only the observed question. A quiet frame without a prompt, or
    /// explicit resumption, distinguishes a new identical question from redraw.
    pub(super) fn dismiss_wait(&mut self, terminal: &str) -> io::Result<()> {
        self.screen_answered.insert(terminal.into(), Instant::now());
        self.http_asks.remove(terminal);
        if let Some(question) = self
            .screen_waits
            .remove(terminal)
            .and_then(Explained::into_question)
        {
            wait_log::ended(terminal, &question);
            if let Some(wait) = self.waits.get_mut(terminal) {
                wait.hidden = Some(question);
                wait.changed = Instant::now();
            }
            self.bump_overlay_revision()?;
        }
        Ok(())
    }
}
