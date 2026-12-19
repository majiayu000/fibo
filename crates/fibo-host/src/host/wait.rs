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
    /// A keypress can leave the same question visible, with a different
    /// selection. Retire the old action even when its reminder stays put.
    pub action: uuid::Uuid,
    /// The provider request observed for this wait. A consumed request can
    /// outlive its screen, but must not advance its successor's reminder.
    pub provider: Option<uuid::Uuid>,
    /// First input hides the screen prompt. An arrow may redraw that same prompt.
    hidden: Option<String>,
}

impl Wait {
    fn changed(&mut self) {
        self.changed = Instant::now();
        self.action = uuid::Uuid::new_v4();
    }

    fn new(session: &str, log: Option<&Content>) -> Self {
        let log = log.filter(|c| c.waits_for_answer());
        Self {
            session: session.into(),
            key: log
                .map(|c| c.event_key(Event::Waiting))
                .unwrap_or_else(|| format!("waiting:{}", uuid::Uuid::new_v4())),
            logged: log.map(|c| c.waiting_episode),
            action: uuid::Uuid::new_v4(),
            provider: None,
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
                action: uuid::Uuid::new_v4(),
                provider: None,
                changed: Instant::now(),
                hidden: None,
            },
        );
    }

    /// Only the observed run and screen can issue an action. Provider prompts
    /// include their own request identity and cannot degrade to screen keys.
    pub(super) fn wait_instance(&self, terminal: &str) -> Option<String> {
        use sha2::{Digest, Sha256};
        let wait = self.waits.get(terminal)?;
        let screen = self.screen_waits.get(terminal).filter(|s| s.waiting())?;
        let s = self.workspace.current_agent(terminal)?;
        if wait.session != s.id || approval::folded(screen) || screen.display_only() {
            return None;
        }
        if crate::screen_plan::requires_context(screen) && screen.context.is_none() {
            return None;
        }
        if screen.rule().is_some_and(|r| r.id == "async_choice")
            && numbered_choices(screen).is_empty()
        {
            return None;
        }
        if crate::screen_plan::is_plan(screen)
            && (screen.plan.is_none()
                || crate::screen_plan::auto_or_manual(screen) == fibo_core::content::PlanMenu::None)
        {
            return None;
        }
        let run = self.run_token(terminal)?;
        let mut hash = Sha256::new()
            .chain_update(run)
            .chain_update(wait.action.as_bytes());
        if let Some(content) = self.workspace.content.get(&s.id) {
            hash.update(serde_json::to_vec(&(&content.waiting, &content.choices)).ok()?);
        }
        if let Some(entry) = self.shown_http_ask(terminal) {
            hash.update(entry.instance.as_bytes());
        } else if screen.blocks_chat_input()
            && crate::agents::adapter(s.runtime).answers().is_some()
        {
            return None;
        }
        Some(format!("{:x}", hash.finalize()))
    }

    pub(super) fn observe_wait(&mut self, terminal: &str, replace: bool) {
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
            Some("working") if self.screen_waits.get(terminal).is_some_and(async_prompt) => (),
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
                    // The next provider read can only confirm this new turn or
                    // dialog. It must not compare against the previous one's action.
                    if new_turn || new_wait {
                        self.http_asks.remove(terminal);
                    }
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
                    wait.changed();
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
        if !self
            .http_asks
            .get(terminal)
            .is_some_and(http_ask::ScopedAsk::consumed)
        {
            self.http_asks.remove(terminal);
        }
        if let Some(question) = self
            .screen_waits
            .remove(terminal)
            .and_then(Explained::into_question)
        {
            wait_log::ended(terminal, &question);
            if let Some(wait) = self.waits.get_mut(terminal) {
                wait.hidden = Some(question);
                wait.changed();
            }
            self.bump_overlay_revision()?;
        }
        Ok(())
    }
}

fn changed() -> io::Error {
    io::Error::other(t!("问题或选项已经变化，未发送按键，请重新查看"))
}

impl Host {
    pub(super) fn check_screen_action(
        &self,
        id: &str,
        instance: &str,
        seen: &Explained,
        live: &Live,
    ) -> io::Result<()> {
        let wait = self.waits.get(id).ok_or_else(changed)?;
        if !self.owns_input(id, live)
            || live.input_at.is_some_and(|at| at > wait.changed)
            || self.wait_instance(id).as_deref() != Some(instance)
            || self.screen_waits.get(id) != Some(seen)
        {
            return Err(changed());
        }
        Ok(())
    }
}

/// A Codex follow-up coexists with a working turn, unlike an approval.
pub(super) fn async_prompt(seen: &Explained) -> bool {
    seen.rule()
        .is_some_and(|r| matches!(r.id.as_str(), "async_choice" | "queued_question"))
}

/// The CLI renders "2) Which?" as "2. Which?". Keep the original wording
/// only when both the question and the numbered answers agree with the screen.
pub(super) fn choice_title<'a>(c: &'a Content, question: &'a str, labels: &[String]) -> &'a str {
    if c.choices == labels && !labels.is_empty() {
        if let Some(title) = c
            .waiting
            .strip_suffix(&format!("（{}）", labels.join(" / ")))
        {
            if let Some((n, rest)) = title.split_once(") ") {
                if n.parse::<usize>().is_ok() && question == format!("{n}. {rest}") {
                    return title;
                }
            }
        }
    }
    question
}

/// The card serializes choices as 1..n. Unknown or missing numbers must
/// not be silently renumbered, even if a log supplies plausible labels.
pub(super) fn numbered_choices(seen: &Explained) -> Vec<String> {
    if let Some(action) = seen.action() {
        return match action {
            crate::agents::menus::Action::Choices(labels) => labels.clone(),
            _ => Vec::new(),
        };
    }
    if !seen
        .rule()
        .is_some_and(|r| matches!(r.id.as_str(), "choice" | "async_choice"))
    {
        return Vec::new();
    }
    if seen.question() == Some("• Queued follow-up inputs") {
        return Vec::new();
    }
    let mut labels = Vec::new();
    if let Ok(hit) = &seen.found {
        for (_, n, text) in hit
            .evidence
            .iter()
            .skip(1) // the title itself can look like option 2
            .filter_map(|l| crate::screen_rules::option(l))
        {
            if n as usize != labels.len() + 1 || text.is_empty() {
                return Vec::new();
            }
            labels.push(text.to_owned());
        }
    }
    // "Other" opens a text field on the computer. A number would not answer.
    if (async_prompt(seen) && labels.last().is_some_and(|s| s == "Other"))
        || (seen.rules.id == "claude"
            && labels
                .last()
                .is_some_and(|s| matches!(s.as_str(), "Type something." | "Type something else")))
        || (seen.rules.id == "opencode"
            && labels.last().is_some_and(|s| s == "Type your own answer"))
    {
        labels.pop();
    }
    if labels.len() < 2 {
        Vec::new()
    } else {
        labels
    }
}

fn menu_key(seen: &Explained, key: &str) -> bool {
    use fibo_core::content::PlanMenu;
    if !seen.waiting() || seen.blocks_chat_input() || seen.display_only() {
        return false;
    }
    if seen.rule().is_some_and(|r| r.id == "queued_question") {
        return key == "shift-left";
    }
    if key == "esc" {
        return true;
    }
    if crate::screen_plan::is_plan(seen) {
        return match crate::screen_plan::auto_or_manual(seen) {
            PlanMenu::AutoOrManual => matches!(key, "1" | "2"),
            PlanMenu::ManualOnly => key == "2",
            PlanMenu::None => false,
        };
    }
    if matches!(key, "up" | "down" | "enter") {
        return true;
    }
    key.len() == 1
        && key
            .parse::<usize>()
            .is_ok_and(|n| (1..=numbered_choices(seen).len()).contains(&n))
}

/// A single menu press is prepared at the head of the PTY writer queue.
/// Never enqueue follow-up text, Enter or a guessed transition.
pub(super) fn press(
    shared: &Shared,
    id: String,
    target: ControlTarget,
    instance: String,
    key: String,
) -> io::Result<()> {
    let terminal = lock(shared)?
        .terminals
        .get(&id)
        .cloned()
        .ok_or_else(changed)?;
    let input = lock(&terminal)?.input.clone();
    let weak = Arc::downgrade(shared);
    let terminal_id = id.clone();
    let (observed, confirmed) = std::sync::mpsc::channel();
    input.write_from(move || {
        let shared = weak.upgrade().ok_or_else(changed)?;
        let host = lock(&shared)?;
        let id = terminal_id.as_str();
        let session = client::agent_control::session(&host.workspace, id, &target)?;
        if !host
            .terminals
            .get(id)
            .is_some_and(|t| Arc::ptr_eq(t, &terminal))
            || host.http_ask(id).is_some()
        {
            return Err(changed());
        }
        let mut live = lock(&terminal)?;
        let tail = live.vt.tail_text(usize::from(live.rows))?;
        let mut seen =
            crate::screen_rules::explain(crate::screen_rules::rules(session.runtime), &tail);
        if crate::screen_plan::requires_context(&seen) {
            approval::bind_context(&mut seen, &live.vt.tail_text(400)?)?;
        }
        host.check_screen_action(id, &instance, &seen, &live)?;
        if !menu_key(&seen, &key) {
            return Err(changed());
        }
        let cursor = live
            .vt
            .terminal()
            .mode(fibo_core::terminal::libghostty_vt::terminal::Mode::DECCKM)
            .unwrap_or(false);
        let bytes = client::key_bytes(&key, cursor)?;
        let at = Instant::now();
        live.input_at = Some(at);
        let _ = observed.send(at);
        Ok(bytes)
    })?;
    let at = confirmed.recv().map_err(|_| changed())?;
    approval::finish_display(&mut *lock(shared)?, &id, at);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen_rules::{default_rules, explain};

    #[test]
    fn the_phone_offers_only_single_key_answers_for_each_active_menu() {
        use fibo_core::model::Agent;
        for (agent, tail) in [
            (Agent::Grok, "Where?\n1 (○) Alpha\n2 (○) Beta\nz (○) Type your answer here\nTab:next answer  Esc:back"),
            (Agent::Kimi, "Where?\n→ [1] Alpha\n[2] Beta\n[3] Other\n↑↓ select  1-3 / ↵ choose  esc cancel"),
            (Agent::Gemini, "Where?\n●  1.  Alpha\n      One place\n   2.  Beta\n   3.  Enter a custom value\nEnter to select · ↑/↓ to navigate · Esc to cancel"),
            (Agent::Hermes, "▸ Where?\n▸ 1. Alpha\n2. Beta\n3. Other (type your answer)\n0/1 answered · ↑/↓ select · Enter confirm and continue · Tab/Shift+Tab switch question · Esc/Ctrl+C cancel"),
        ] {
            let read = |s: &str| explain(crate::screen_rules::bundled(agent), s);
            let seen = read(tail);
            assert_eq!(seen.question(), Some("Where?"), "{agent:?}");
            assert_eq!(numbered_choices(&seen), ["Alpha", "Beta"], "{agent:?}");
            assert!(menu_key(&seen, "2"));
            assert!(!menu_key(&seen, "3"));
            assert_ne!(read(&tail.replace("Beta", "Gamma")), seen);
            assert!(!read(&format!("{tail}\nanswer received")).waiting());
        }
        // Kimi 2.10.1 goes to a review page even for one question.
        for page in [
            "? Where?\n→ [1] Alpha\n[2] Beta\n[3] Other\n↑↓ select  1-3 / ↵ choose  ←/→/tab switch  esc cancel",
            "Ready to submit your answers?\n→ [1] Submit\n[2] Cancel\n↑↓ select  1/2 choose  ↵ confirm  ←/→/tab switch  esc cancel",
        ] {
            let seen = explain(crate::screen_rules::bundled(Agent::Kimi), page);
            assert!(seen.display_only());
            assert!(!menu_key(&seen, "1"));
            assert!(!menu_key(&seen, "enter"));
        }
        let oc = serde_json::from_str::<serde_json::Value>(include_str!(
            "../../../../plugins/opencode/agent.json"
        ))
        .unwrap();
        let rules = Arc::new(
            crate::screen_rules::Rules::parse(
                &oc["screen_rules"].to_string(),
                crate::screen_rules::Source::Bundled,
            )
            .unwrap(),
        );
        let single = "Where?\n1. Alpha\n2. Beta\n3. Type your own answer\n↑↓ select  enter submit  esc dismiss";
        let seen = explain(rules.clone(), single);
        assert_eq!(numbered_choices(&seen), ["Alpha", "Beta"]);
        assert!(!menu_key(&seen, "3"));
        let multi = explain(rules, &single.replace("submit", "toggle"));
        assert!(multi.display_only());
        assert!(!menu_key(&multi, "enter"));
        assert!(!menu_key(&multi, "1"));
        // A running host can still have the permission-only 0.2.4 plugin loaded.
        let mut old = oc["screen_rules"].clone();
        old["rules"].as_array_mut().unwrap().truncate(1);
        let old = Arc::new(
            crate::screen_rules::Rules::parse(
                &old.to_string(),
                crate::screen_rules::Source::Bundled,
            )
            .unwrap(),
        );
        assert!(!explain(old.clone(), single).waiting());
        assert!(explain(old, "$ echo ok\nAllow once   Allow always   Reject").blocks_chat_input());
    }

    #[test]
    fn codex_notes_and_the_free_text_row_are_not_answers() {
        let popup = "  Question 1/1 (1 unanswered)\n  Choose an option.\n\n  › 1. Alpha              First choice.\n    2. Beta               Second choice.\n    3. None of the above  Optionally, add details in notes (tab)\n\n  tab to add notes | enter to submit answer | esc to interrupt";
        let read = |s: &str| explain(crate::screen_rules::bundled(Agent::Codex), s);
        let narrow = "  Question 1/1 (1 unanswered) · auto-resolves in\n  Which phone-walk color?\n\n  › 1. Alpha              first color\n    2. Beta               second color\n    3. None of the above  Optionally, add\n                          details in notes (tab)\n\n  tab to add notes | enter to submit answer\n  esc to interrupt\n";
        assert_eq!(numbered_choices(&read(narrow)), ["Alpha", "Beta"]);
        let question = read(popup);
        assert_eq!(numbered_choices(&question), ["Alpha", "Beta"]);
        assert!(menu_key(&question, "2"));
        assert!(!menu_key(&question, "3"));
        assert!(read(&popup.replace("1/1", "1/2")).display_only());
        let notes = popup.replace(
            "tab to add notes | enter to submit answer | esc to interrupt",
            "› Add notes\n  tab or esc to clear notes | enter to submit answer",
        );
        assert!(read(&notes).display_only());
        assert!(!menu_key(&read(&notes), "enter"));
    }

    #[test]
    fn arrow_menus_are_navigated_without_digit_shortcuts() {
        use fibo_core::model::Agent;
        for (agent, tail) in [
            (Agent::Cursor, "Question 1 of 1\n1. Where?\n› [ ] Alpha\n[ ] Beta\n↑/↓ option · ←/→ question · Space select · Enter n\next/submit · Esc to skip"),
            (Agent::Dsh, "Question\nWhere?\n› Alpha\nBeta\nOther…\n↑↓ move · enter select · \"Other…\" for free text · esc skip"),
            (Agent::Dsh, "Where?\n› 1. Alpha\n2. Beta\n↑/↓ • Tab custom • Enter • Esc interrupt\ndsh >"),
            (Agent::Pi, "────\nWhere?\n→ Alpha\nBeta\n↑↓ navigate  enter select  escape/ctrl+c cancel\n────\n~/work\n0.0%/0 (auto)       unknown"),
            (Agent::Pi, "────\nWhere?\nAlpha\n→ Beta\n↑↓ navigate  enter select  escape/ctrl+c cancel\n────\n~/work (main)\n↑204  1.8%/128k       example"),
        ] {
            let seen = explain(crate::screen_rules::bundled(agent), tail);
            assert_eq!(seen.question(), Some("Where?"));
            assert!(numbered_choices(&seen).is_empty());
            assert!(menu_key(&seen, "down") && menu_key(&seen, "enter"));
            assert!(!menu_key(&seen, "1"));
            assert!(!explain(crate::screen_rules::bundled(agent), &format!("{tail}\nDone")).waiting());
        }
    }

    #[test]
    fn a_phone_can_only_act_on_numbers_from_the_observed_screen() {
        let (mut host, root) = crate::host::tests::fixture();
        host.workspace = fibo_core::sample::every_state();
        let id = "pty-running";
        host.bind_process(std::process::id(), id, "running");
        let c = Arc::make_mut(host.workspace.content.get_mut("running").unwrap());
        c.turn = fibo_core::content::Turn::Waiting;
        c.waiting = "Old question".into();
        c.choices = vec!["production".into(), "staging".into()];
        let original = include_str!("../../tests/fixtures/screens/claude/choice-deploy.txt");
        let observe = |host: &mut Host, screen: &str| {
            let seen = explain(default_rules(), screen);
            assert!(seen.waiting());
            host.set_screen_wait(id, Some(seen)).unwrap();
            fibo_core::remote_cards::cards(
                &host.snapshot(),
                &host.recognition,
                fibo_core::content::now(),
            )
            .into_iter()
            .find(|c| c.id == id)
            .unwrap()
        };
        let card = observe(&mut host, original);
        assert!(card.wait_instance.is_some());
        let text = card.waiting.unwrap();
        assert!(text.contains("要部署到哪个环境"), "{text}");
        assert!(
            text.contains("1. staging") && text.contains("2. production"),
            "{text}"
        );
        assert!(!text.contains("Type something"));
        assert!(!menu_key(
            &explain(
                default_rules(),
                &original.replace("Type something.", "Type something else")
            ),
            "3"
        ));
        let changed = observe(&mut host, &original.replace("staging", "preview"));
        assert_ne!(card.wait_instance, changed.wait_instance);
        assert!(changed.waiting.unwrap().contains("1. preview"));
        let gap = original.replace("2. production", "4. production");
        assert!(!menu_key(&explain(default_rules(), &gap), "1"));
        assert!(menu_key(&explain(default_rules(), &gap), "down"));
        assert_eq!(host.workspace.content["running"].waiting, "Old question");
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_a_menu_with_its_own_plan_body_can_offer_a_plan_start() {
        let (mut host, root) = crate::host::tests::fixture();
        host.workspace = fibo_core::sample::every_state();
        let id = "pty-running";
        host.bind_process(std::process::id(), id, "running");
        let original = include_str!("../../tests/fixtures/screens/claude/plan-wide-real.txt");
        let mut seen = explain(default_rules(), original);
        let log = Arc::make_mut(host.workspace.content.get_mut("running").unwrap());
        log.turn = fibo_core::content::Turn::Waiting;
        log.waiting = "Old plan".into();
        log.choices = vec!["Old option".into()];
        host.set_screen_wait(id, Some(seen.clone())).unwrap();
        assert!(host.wait_instance(id).is_none());
        approval::bind_context(&mut seen, original).unwrap();
        host.set_screen_wait(id, Some(seen)).unwrap();
        let view = host.snapshot();
        let content = &view.content["running"];
        assert!(content.wait_instance.is_some());
        assert!(content.waiting.contains("walk-plan"));
        assert!(!content.waiting.contains("BYPASS"));
        assert!(content.choices.is_empty());
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn same_words_cannot_authorize_another_command_plan_or_execution() {
        let (mut host, root) = crate::host::tests::fixture();
        host.workspace = fibo_core::sample::every_state();
        let id = "pty-running";
        let pid = std::process::id();
        host.bind_process(pid, id, "running");
        let observe = |host: &mut Host, body: &str| {
            let mut menu = explain(default_rules(), body);
            approval::bind_context(&mut menu, body).unwrap();
            host.set_screen_wait(id, Some(menu)).unwrap();
            host.wait_instance(id).unwrap()
        };
        for (body, old, new) in [
            (
                include_str!("../../tests/fixtures/screens/claude/approval-bash.txt"),
                "feat/x",
                "feat/y",
            ),
            (
                include_str!("../../tests/fixtures/screens/claude/plan-wide-real.txt"),
                "walk-plan",
                "another-plan",
            ),
        ] {
            let original = observe(&mut host, body);
            assert_eq!(original, observe(&mut host, body));
            assert_ne!(original, observe(&mut host, &body.replace(old, new)));
            host.set_screen_wait(id, None).unwrap();
            assert_ne!(original, observe(&mut host, body));
            let action = host.wait_instance(id).unwrap();
            host.agent_pids.remove(&pid);
            assert!(host.wait_instance(id).is_none());
            host.bind_process(pid, id, "running");
            assert_ne!(host.wait_instance(id).as_ref(), Some(&action));
        }
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn both_plan_menus_restrict_the_bypass_variant_to_manual_or_cancel() {
        let old = include_str!("../../tests/fixtures/screens/claude/plan-keep-planning-2.0.txt");
        let bypass = old.replace(
            "Yes, and auto-accept edits",
            "Yes, and switch to BYPASS PERMISSIONS",
        );
        for text in [
            &bypass,
            include_str!("../../tests/fixtures/screens/claude/plan-wide-real.txt"),
        ] {
            let seen = explain(default_rules(), text);
            assert!(menu_key(&seen, "2") && menu_key(&seen, "esc"));
            for key in ["1", "enter", "3", "up"] {
                assert!(!menu_key(&seen, key), "{key}");
            }
        }
        assert!(menu_key(&explain(default_rules(), old), "1"));
        let approval = explain(
            default_rules(),
            include_str!("../../tests/fixtures/screens/claude/approval-bash.txt"),
        );
        assert!(!menu_key(&approval, "enter"));
    }

    #[test]
    fn codex_queued_question_is_actionable_while_the_program_keeps_working() {
        use crate::program_status::Said;
        use fibo_core::content::Turn;
        let (mut host, root) = crate::host::tests::fixture();
        host.workspace = fibo_core::sample::every_state();
        let id = "pty-running";
        host.bind_process(std::process::id(), id, "running");
        let log = Arc::make_mut(host.workspace.content.get_mut("running").unwrap());
        log.turn = Turn::Waiting;
        log.waiting = "2) Which phone-walk shape?（Circle / Star / Triangle）".into();
        log.choices = vec!["Circle".into(), "Star".into(), "Triangle".into()];
        let show = |host: &mut Host, text: &str| {
            let seen =
                crate::screen_rules::explain(crate::screen_rules::bundled(Agent::Codex), text);
            assert!(seen.waiting(), "{text}");
            host.set_screen_wait(id, Some(seen)).unwrap();
            host.program_said(
                id,
                Some(Said {
                    child_pending: false,
                    state: "working".into(),
                    kind: None,
                    progress: None,
                    app: "codex".into(),
                    title: String::new(),
                    msg: String::new(),
                }),
            )
            .unwrap();
            fibo_core::remote_cards::cards(
                &host.snapshot(),
                &host.recognition,
                fibo_core::content::now(),
            )
            .into_iter()
            .find(|c| c.id == id)
            .unwrap()
        };
        let queued = concat!(
            "• Queued follow-up inputs\n  ? 1 question\n    ⇧← to answer\n\n",
            "› Ask Codex to do anything\n\n  GPT-6"
        );
        let folded = show(&mut host, queued);
        assert!(folded.wait_instance.is_some());
        assert_eq!(
            serde_json::to_value(folded.wait_kind).unwrap(),
            "queued_question"
        );
        for countdown in [" · 9s", " · 8s", ""] {
            let ticking = queued.replace("? 1 question", &format!("? 1 question{countdown}"));
            let card = show(&mut host, &ticking);
            assert_eq!(card.wait_instance, folded.wait_instance);
            assert_eq!(serde_json::to_value(card.phase).unwrap(), "waiting");
        }
        let open = concat!(
            "• Queued follow-up inputs\n\n  2. Which phone-walk\n     shape?\n\n",
            "  › 1. Circle\n    2. Star\n    3. Triangle\n    4. Other\n\n",
            "  enter submit\n  ⌃] skip\n  ⇧→ main prompt"
        );
        let card = show(&mut host, open);
        assert_ne!(folded.wait_instance, card.wait_instance);
        assert!(card.wait_instance.is_some());
        assert_eq!(serde_json::to_value(card.phase).unwrap(), "waiting");
        assert_eq!(
            card.waiting.unwrap(),
            "2) Which phone-walk shape?\n1. Circle\n2. Star\n3. Triangle"
        );
        let next = show(&mut host, &open.replace("Star", "Moon"));
        assert_ne!(card.wait_instance, next.wait_instance);
        assert!(next.waiting.unwrap().contains("2. Moon"));
        for incomplete in [
            open.replace("2. Which phone-walk\n     shape?", ""),
            open.replace("    2. Star\n", ""),
        ] {
            let card = show(&mut host, &incomplete);
            assert!(card.wait_instance.is_none(), "{incomplete}");
        }
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }
}
