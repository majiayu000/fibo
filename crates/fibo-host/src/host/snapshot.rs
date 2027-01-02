//! The workspace sent to clients, with current runtime observations overlaid.
use super::*;

impl Host {
    pub(super) fn snapshot(&self) -> Workspace {
        // Clients see the sessions in a terminal, and recent ones.
        let mut w = self.overlaid(|s| s.terminal.is_some() || self.index.recent(s.updated));
        w.project_due_start_times();
        w
    }
    /// `snapshot` with only the sessions current in a terminal: what the log of states reads
    /// after every commit. The others are thousands, and copying them for it cost 2 M of the
    /// 28 M instructions a refresh took (12-25).
    pub(super) fn current_snapshot(&self) -> Workspace {
        self.overlaid(|s| s.current && s.terminal.is_some())
    }
    fn overlaid(&self, keep: impl Fn(&AgentSession) -> bool) -> Workspace {
        let mut w = self.retained(keep);
        self.overlay(&mut w);
        w
    }
    /// Close uses the snapshot's evidence plus any bytes the reader has already
    /// received but not published (e.g. while waiting for the screen to settle).
    /// Inspect only the target. No PTY writes or external calls under either lock.
    pub(super) fn review_snapshot(&self, run: Option<&AgentRun>) -> io::Result<Workspace> {
        let mut facts = self.snapshot();
        let Some(run) = run else {
            return Ok(facts);
        };
        let id = run.terminal.as_str();
        if self.live_run(run).is_none() {
            facts.agent_runs.remove(&run.session);
            return Ok(facts);
        }
        let Some(s) = facts.current_agent(id) else {
            return Ok(facts);
        };
        let (session, runtime) = (s.id.clone(), s.runtime);
        let Some(c) = facts.content.get_mut(&session) else {
            return Ok(facts);
        };
        let pending = if let Some(terminal) = self.terminals.get(id) {
            let (tail, busy) = {
                let live = lock(terminal)?;
                let tail = live.vt.tail_text(usize::from(live.rows))?;
                let busy = live.exited
                    || live
                        .reports
                        .pending(self.recognition.terminal_reports.get(id))
                    || (!self.title_busy.contains_key(id)
                        && crate::agents::adapter(runtime).title_busy(&live.title) == Some(true));
                (tail, busy)
            };
            busy || crate::screen_rules::explain(crate::screen_rules::rules(runtime), &tail)
                .waiting()
                || crate::screen_ask::first_ask(&tail)
                || (!self.screen_busy.contains_key(id)
                    && crate::agents::adapter(runtime).screen_busy(&tail) == Some(true))
                || found_shells::reports_background(runtime, &tail)
        } else {
            true
        };
        if pending {
            std::sync::Arc::make_mut(c).live_pending = true;
        }
        Ok(facts)
    }
    /// What changed since `base`. Content is shared with the host's own, so what no one
    /// changed compares by pointer and nothing is copied.
    #[cfg(test)]
    pub(super) fn brief(
        &self,
        base: Option<&fibo_core::workspace_delta::Index>,
        fields: bool,
        hashes: &mut fibo_core::workspace_delta::Hashes,
    ) -> serde_json::Result<(
        fibo_core::workspace_delta::Delta,
        fibo_core::workspace_delta::Index,
    )> {
        fibo_core::workspace_delta::diff_with(self.snapshot(), base, fields, hashes)
    }
    /// Runtime observations over the log's word: only ever on a current session's content.
    fn overlay(&self, w: &mut Workspace) {
        // A spinning title is a turn running even where the log shows none, as when only
        // the tail of a long turn was read. Never the other way: a still title proves
        // nothing the log has not said.
        for s in w.agent_sessions.iter().filter(|s| s.current) {
            let Some(terminal) = &s.terminal else {
                continue;
            };
            if self.recognition.asks_first(terminal) {
                if let Some(c) = w.content.get_mut(&s.id) {
                    std::sync::Arc::make_mut(c).live_pending = true;
                }
            }
            let title = self.title_busy.get(terminal);
            let screen = self.screen_busy.get(terminal);
            if title.is_none() && screen.is_none() {
                continue;
            }
            let Some(c) = w.content.get_mut(&s.id) else {
                continue;
            };
            // In the same second, only cues first seen after the recorded end can start
            // a new turn. Repeated observations of an old spinner keep its original time.
            use fibo_core::content::Turn;
            let ended = c.ended_turn();
            let waiting = c.turn == Turn::Waiting;
            // A title that kept spinning through the prompt cannot overrule a working
            // line that came back after it. Check each cue before preferring the title.
            let since = |cue: Option<&BusyCue>| {
                cue.filter(|cue| cue.session == s.id && cue.after(ended))
                    .filter(|cue| !waiting || cue.since >= c.signal_at)
                    .map(|cue| cue.since)
            };
            let (since, cue, detail) = match (since(title), since(screen)) {
                (Some(since), _) => (since, "标题", "终端标题在转圈，日志里还没看到这一轮"),
                (None, Some(since)) => (
                    since,
                    "画面在跑",
                    "画面上有在跑的计时行，日志里还没看到这一轮",
                ),
                (None, None) => continue,
            };
            // A spinner between turns and an idle program are conflicting signals,
            // not an interrupted turn. Keep the recorded end, but do not close the pane.
            if ended.is_some()
                && self
                    .recognition
                    .terminal_reports
                    .get(terminal)
                    .is_some_and(|r| r.state == "idle")
            {
                Arc::make_mut(c).live_pending = true;
                continue;
            }
            let working = waiting
                || c.turn == Turn::Running
                || c.background.is_some_and(|b| b.keeps_working());
            // An answer or a timeout can dismiss the prompt before the next hook arrives.
            let asking = s
                .terminal
                .as_ref()
                .and_then(|t| self.screen_waits.get(t))
                .is_some_and(|e| e.question().is_some());
            // A parent's timer or title cannot answer its child's question.
            let resumed = waiting && !asking && c.signal != crate::content::CHILD_SIGNAL;
            // A turn already running is left as the host holds it, not copied.
            if working && !resumed {
                continue;
            }
            let c = std::sync::Arc::make_mut(c);
            if !working {
                c.turn = Turn::Running;
                c.turn_started = since;
                c.progress_at = None;
                c.turn_start_source = None;
                c.signal = cue.into();
                c.signal_at = since;
                c.signal_detail = detail.into();
            }
            if resumed {
                c.turn = Turn::Running;
                c.end_wait(Turn::Waiting, since);
                c.waiting.clear();
                c.choices.clear();
                c.signal = cue.into();
                c.signal_at = since;
                c.signal_detail = t!("提问框已消失，终端显示任务正在继续").into();
            }
        }
        for wait in self.waits.values() {
            if let Some(c) = w.content.get_mut(&wait.session) {
                Arc::make_mut(c).project_wait(&wait.key, wait.logged);
            }
        }
        // A prompt visible on a live agent's screen outranks a log that has not caught up.
        // The source stays marked so it is never mistaken for a transcript record.
        for s in w.agent_sessions.iter().filter(|s| s.current) {
            let Some(seen) = s.terminal.as_ref().and_then(|t| self.screen_waits.get(t)) else {
                continue;
            };
            let Some(c) = w.content.get_mut(&s.id).map(std::sync::Arc::make_mut) else {
                continue;
            };
            c.live_pending |= seen.waiting();
            c.approval = seen.approval().unwrap_or_default().to_owned();
            // The first banner can precede the asynchronous provider lookup.
            c.permission_prompt = seen.blocks_chat_input() && c.approval.is_empty();
            c.plan_menu = crate::screen_plan::auto_or_manual(seen);
            c.question_open = seen.open_question();
            c.own_answer = wait::own::takes_own_answer(s.runtime, seen);
            if let Some(t) = &s.terminal {
                self.withdraw_plan_approval(t, seen, c);
                self.overlay_http_ask(t, c);
                c.wait_instance = self.wait_instance(t);
            }
            match seen.question() {
                Some(question) if c.turn != fibo_core::content::Turn::Waiting => {
                    c.turn = fibo_core::content::Turn::Waiting;
                    c.choice_notes = Default::default();
                    c.waiting = format!("{question}{}", fibo_core::program_state::FROM_SCREEN);
                    // The episode the log or a hook will record for this same dialog.
                    c.begin_wait();
                    c.signal = "画面".into();
                    c.signal_detail = seen.detail();
                }
                Some(_) => (),
                None => c.screen_check = seen.fallback(),
            }
            // Numbered buttons and their labels must describe the same observation.
            // A transcript from an earlier dialog may still be waiting for input.
            if let Some(question) = seen.question() {
                if seen.display_only() || seen.blocks_chat_input() && !c.choices.is_empty() {
                    c.waiting = question.to_owned();
                    c.choices.clear();
                } else if seen.rule().is_some_and(|r| r.id == "queued_question") {
                    c.waiting = fibo_core::remote_cards::QUEUED_QUESTION.into();
                    c.choices.clear();
                } else if matches!(
                    seen.action(),
                    Some(crate::agents::menus::Action::Choices(_))
                ) || seen
                    .rule()
                    .is_some_and(|r| matches!(r.id.as_str(), "choice" | "async_choice"))
                {
                    let labels = wait::numbered_choices(seen);
                    let original = self
                        .workspace
                        .content
                        .get(&s.id)
                        .map_or(question, |log| wait::choice_title(log, question, &labels));
                    c.show_choices(original, labels);
                } else if crate::screen_plan::is_plan(seen) {
                    c.waiting = seen.plan.as_deref().unwrap_or(question).to_owned();
                    c.choices.clear();
                }
            }
        }
        // The program's own report takes precedence unless its turn and
        // the prompt on screen are about different things.
        for s in w.agent_sessions.iter().filter(|s| s.current) {
            let Some(id) = &s.terminal else { continue };
            let Some(r) = self.recognition.terminal_reports.get(id) else {
                continue;
            };
            if let Some(c) = w.content.get_mut(&s.id) {
                if self.keeps_prompt(id, &r.state, Some(c)) {
                    continue;
                }
                fibo_core::program_state::apply(Arc::make_mut(c), r);
            }
        }
        // A job left in the background keeps a stopped turn working; a server does not.
        // After the program's report: Codex says `done` when its turn ends, which says
        // nothing of the terminals it left running and would clear what they were seen do.
        self.overlay_shells(w);
        self.keep_ended_turns(w);
    }

    /// Keep the same wait event when the program reports a change.
    pub(super) fn report_keeps_prompt(&self, id: &str, state: &str) -> bool {
        let log = self.waits.get(id).and_then(|wait| {
            self.workspace
                .content
                .get(&wait.session)
                .filter(|c| c.active_wait() == wait.logged)
        });
        self.keeps_prompt(id, state, log.map(AsRef::as_ref))
    }

    fn keeps_prompt(&self, id: &str, state: &str, card: Option<&Content>) -> bool {
        // The parent can keep working or finish while the child still waits.
        if matches!(state, "working" | "idle" | "done")
            && card.is_some_and(|c| {
                c.signal == crate::content::CHILD_SIGNAL && c.active_wait().is_some()
            })
        {
            return true;
        }
        // Codex reports the model turn: a follow-up can interrupt work, and
        // finishing the plan still leaves its implementation menu to answer.
        self.screen_waits.get(id).is_some_and(|seen| match state {
            "working" => wait::async_prompt(seen),
            "done" => {
                seen.rules.id == "codex" && seen.rule().is_some_and(|r| r.id == "implement_plan")
            }
            _ => false,
        })
    }

    /// The workspace with only the sessions to `keep` and their content. Sessions are
    /// filtered before they are copied: the store keeps every session it ever bound, and a
    /// long-used install had 5068 of them for 1540 sent, all copied on each reply to be
    /// thrown away. Content is shared, not copied. Every field is named, so one added to the
    /// workspace fails to build here rather than going missing from the reply.
    fn retained(&self, keep: impl Fn(&AgentSession) -> bool) -> Workspace {
        let Workspace {
            revision,
            last_left,
            settings,
            outcome_history,
            outcome_versions,
            task_outcomes,
            task_logs,
            pending_tasks,
            lost_agents,
            agent_launch,
            agent_runs: _,
            agent_starts,
            background_jobs,
            quiet_spaces,
            space_last_cwd,
            pinned_terminals,
            seen_turns,
            scheduled,
            due_start_times: _,
            task_steps,
            review_branches,
            spaces,
            tasks,
            tabs,
            terminals,
            agent_sessions,
            content,
        } = &self.workspace;
        let agent_sessions: Vec<_> = (agent_sessions.iter())
            .filter(|s| keep(s))
            .cloned()
            .collect();
        let content = content.for_sessions(&agent_sessions);
        Workspace {
            revision: *revision,
            last_left: *last_left,
            settings: settings.clone(),
            outcome_history: outcome_history.clone(),
            outcome_versions: outcome_versions.clone(),
            task_outcomes: task_outcomes.clone(),
            task_logs: task_logs.clone(),
            pending_tasks: pending_tasks.clone(),
            lost_agents: lost_agents.clone(),
            agent_launch: agent_launch.clone(),
            agent_runs: self.agent_runs(),
            agent_starts: agent_starts.clone(),
            background_jobs: background_jobs.clone(),
            quiet_spaces: quiet_spaces.clone(),
            space_last_cwd: space_last_cwd.clone(),
            pinned_terminals: pinned_terminals.clone(),
            seen_turns: seen_turns.clone(),
            scheduled: scheduled.clone(),
            due_start_times: Default::default(),
            task_steps: task_steps.clone(),
            review_branches: review_branches.clone(),
            spaces: spaces.clone(),
            tasks: tasks.clone(),
            tabs: tabs.clone(),
            terminals: terminals.clone(),
            agent_sessions,
            content,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Agent, Arc};
    use crate::content::{ChildDialog, Children, Parser};
    use fibo_core::content::Turn;

    fn asking(child: &str) -> Children {
        Children {
            running: 1,
            waiting: Some(ChildDialog {
                id: (child.into(), 1),
                text: format!("子 Agent {child}：Continue?"),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn a_child_wait_outlasts_the_parent_programs_reports() {
        let (mut host, root) = crate::host::tests::fixture();
        host.workspace = fibo_core::sample::every_state();
        let id = "pty-split-two";
        let mut parser = Parser::default();
        parser.card.interactive = true;
        parser.card.turn = Turn::Completed;
        parser.children(&asking("alpha"), 10, Default::default());
        *host.workspace.content.get_mut("split-two").unwrap() = Arc::new(parser.card);
        host.observe_wait(id, false);
        let first = host.snapshot().content["split-two"].clone();
        assert!(first.waiting_event.is_some());
        let mut scanner = crate::program_status::Scanner::default();
        let mut report = |state: &str| {
            scanner
                .scan(format!("\x1b]7501;state={state}:app=codex\x07").as_bytes())
                .change
                .unwrap()
        };
        for state in ["working", "idle", "done"] {
            host.program_said(id, report(state)).unwrap();
            let snapshot = host.snapshot();
            let live = &snapshot.content["split-two"];
            assert_eq!(live.turn, Turn::Waiting, "{state}");
            assert_eq!(live.waiting_event, first.waiting_event, "{state}");
            assert!(live.same_unanswered_wait(&first), "{state}");
            let phone = fibo_core::remote_cards::cards(&snapshot, &host.recognition, 11)
                .into_iter()
                .find(|c| c.id == id)
                .unwrap();
            assert_eq!(phone.status.as_deref(), Some("waiting"));
            assert_eq!(phone.waiting.as_deref(), Some(first.waiting.as_str()));
            assert!(phone.needs_you && phone.wait_instance.is_none());
        }
        // A host can inherit the program report before it has observed any wait.
        host.waits.clear();
        assert_eq!(host.snapshot().content["split-two"].turn, Turn::Waiting);
        host.program_said(id, report("error")).unwrap();
        let failed = &host.snapshot().content["split-two"];
        assert_eq!(failed.turn, Turn::Error);
        assert!(
            failed.live_pending,
            "the child still vetoes closing the pane"
        );
        host.program_said(id, None).unwrap();
        assert_eq!(host.snapshot().content["split-two"].turn, Turn::Waiting);
        drop(host);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_child_wait_outlasts_the_parent_timer_until_the_child_replies() {
        let (mut host, root) = crate::host::tests::fixture();
        host.workspace = fibo_core::sample::every_state();
        let id = "pty-split-two";
        let mut parser = Parser::default();
        parser.card.turn = Turn::Running;
        parser.children(&asking("alpha"), 10, Default::default());
        *host.workspace.content.get_mut("split-two").unwrap() = Arc::new(parser.card.clone());
        host.screen_busy(id, "• Working (1s • esc to interrupt)")
            .unwrap();
        let first = host.snapshot().content["split-two"].clone();
        assert_eq!(first.turn, Turn::Waiting);
        assert!(first.waiting.contains("alpha"));
        host.title_changed(id, "⠋ working").unwrap();
        parser.children(&asking("beta"), 11, Default::default());
        *host.workspace.content.get_mut("split-two").unwrap() = Arc::new(parser.card.clone());
        let next = host.snapshot().content["split-two"].clone();
        assert_eq!(next.turn, Turn::Waiting);
        assert!(next.waiting.contains("beta"));
        assert_ne!(first.active_wait(), next.active_wait());
        parser.children(&Children::default(), 12, Default::default());
        *host.workspace.content.get_mut("split-two").unwrap() = Arc::new(parser.card);
        assert_eq!(host.snapshot().content["split-two"].turn, Turn::Running);
        drop(host);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn codex_numbered_question_keeps_only_its_own_notes_on_the_phone_card() {
        let (mut host, root) = crate::host::tests::fixture();
        host.workspace = fibo_core::sample::every_state();
        let id = "pty-running";
        host.bind_process(std::process::id(), id, "running");
        let mut parser = crate::content::Parser::default();
        let event = serde_json::json!({
            "type": "event_msg",
            "payload": {
                "type": "request_user_input",
                "questions": [{
                    "header": "Shape",
                    "question": "2) Which shape?",
                    "options": [
                        {"label": "Circle", "description": "Round"},
                        {"label": "Star", "description": "Five points"},
                        {"label": "Triangle", "description": "Three sides"}
                    ]
                }]
            }
        });
        parser.add(
            Agent::Codex,
            &serde_json::to_vec(&event).unwrap(),
            Default::default(),
        );
        assert_eq!(
            parser.card.notes_for_choices(),
            ["Round", "Five points", "Three sides"]
        );
        *host.workspace.content.get_mut("running").unwrap() = Arc::new(parser.card);
        let screen = concat!(
            "  Question 1/1 (1 unanswered)\n  2. Which shape?\n\n",
            "  › 1. Circle             Round\n    2. Star               Five points\n",
            "    3. Triangle           Three sides\n",
            "    4. None of the above  Optionally, add details in notes (tab)\n\n",
            "  tab to add notes | enter to submit answer | esc to interrupt"
        );
        let mut card = |text: &str| {
            let seen =
                crate::screen_rules::explain(crate::screen_rules::bundled(Agent::Codex), text);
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
        let same = card(screen);
        assert_eq!(same.choice_notes, ["Round", "Five points", "Three sides"]);
        assert_eq!(
            same.waiting.unwrap(),
            "2) Which shape?\n1. Circle\n2. Star\n3. Triangle"
        );
        for title in ["Which shape?", "3. Which shape?", "Which comes last?"] {
            assert!(
                card(&screen.replace("2. Which shape?", title))
                    .choice_notes
                    .is_empty(),
                "{title}"
            );
        }
        assert!(card(&screen.replace("Star", "Moon"))
            .choice_notes
            .is_empty());
        drop(host);
        std::fs::remove_dir_all(root).unwrap();
    }
}
