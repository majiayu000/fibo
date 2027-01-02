//! The `Workspace` methods that change it; the ones that only read stay in `model.rs`.
use super::*;

fn remind_in_an_hour() -> Outcome {
    Outcome::Deferred {
        reason: t!("在手机上选了稍后提醒").into(),
        until: crate::time::now() + 3600,
    }
}

fn validate_outcome(outcome: &Outcome) -> Result<(), String> {
    if let Outcome::Deferred { reason, until } = outcome
        && (reason.trim().is_empty() || *until == 0)
    {
        return Err(t!("稍后再看需要原因和时间").into());
    }
    Ok(())
}

impl Settings {
    /// Applying the same choice twice is harmless. A third value belongs to
    /// someone else's change and must be shown before it can be replaced.
    pub fn changed(&self, change: Setting) -> Result<Self, String> {
        fn choose<T: Eq>(current: T, seen: T, value: T) -> Result<T, String> {
            if current != seen && current != value {
                return Err(t!("这项设置刚被改过，请核对最新值后再选").into());
            }
            Ok(value)
        }

        let mut next = self.clone();
        match change {
            Setting::Notifications { seen, value } => {
                next.notifications = choose(self.notifications, seen, value)?
            }
            Setting::Sound { seen, value } => next.sound = choose(self.sound, seen, value)?,
            Setting::StaleDays { seen, value } => {
                next.stale_days = choose(self.stale_days, seen, value)?
            }
            Setting::AwayMinutes { seen, value } => {
                next.away_minutes = choose(self.away_minutes, seen, value)?
            }
            Setting::DefaultAgent { seen, value } => {
                next.default_agent = choose(self.default_agent, seen, value)?
            }
            Setting::KeepAwake { seen, value } => {
                next.keep_awake = choose(self.keep_awake, seen, value)?
            }
        }
        if !(1..=365).contains(&next.stale_days) || !(1..=1440).contains(&next.away_minutes) {
            return Err(t!("天数须为 1–365，离开分钟数须为 1–1440").into());
        }
        Ok(next)
    }
}

impl Workspace {
    fn space_mut(&mut self, id: &str) -> Result<&mut Space, String> {
        self.spaces
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| t!("空间不存在").into())
    }

    fn edit_review_branch(
        &mut self,
        parent: &str,
        child: &str,
        attach: bool,
    ) -> Result<(), String> {
        if let Some(linked) = self.review_branches.get(child) {
            if linked != parent {
                return Err(t!("这条支线已经关联到其他会话").into());
            }
            if !attach {
                self.review_branches.remove(child);
                return Ok(());
            }
        }
        if !attach {
            return Ok(());
        }
        if ![parent, child]
            .into_iter()
            .all(|id| self.agent_sessions.iter().any(|s| s.id == id))
        {
            return Err(t!("Agent 会话不存在").into());
        }
        let mut cursor = parent;
        // One parent per branch. Walking the parents also catches a branch linked to itself.
        loop {
            if cursor == child {
                return Err(t!("这会让支线回到自身").into());
            }
            let Some(next) = self.review_branches.get(cursor) else {
                break;
            };
            cursor = next;
        }
        self.review_branches.insert(child.into(), parent.into());
        Ok(())
    }

    /// An outcome edit made on what the sender saw: refused once the session's outcome
    /// changed or its Agent began another turn. A resend uses its original receipt.
    fn check_seen(&self, id: &str, seen: &SeenSession) -> Result<&AgentSession, String> {
        let session = self
            .agent_sessions
            .iter()
            .find(|s| s.id == id)
            .ok_or(t!("Agent 会话不存在"))?;
        if session.outcome != seen.outcome {
            return Err(t!("这个会话的结局刚被改过，看一眼再定").into());
        }
        let turn = self.current_turn(id).unwrap_or_default();
        if turn != seen.turn {
            return Err(t!("Agent 又开始了新的一轮，没有标记；看完这一轮再定").into());
        }
        Ok(session)
    }
    fn complete_review(
        &mut self,
        facts: &Workspace,
        id: &str,
        seen: &SeenSession,
        version: &str,
        run: Option<&AgentRun>,
        input: Option<u64>,
    ) -> Result<(), String> {
        let session = facts.check_seen(id, seen)?;
        if facts.session_outcome_version(id).as_deref() != Some(version) {
            return Err(t!("这次看到的结局已变，请刷新后再操作").into());
        }
        if run.is_some() && (input.is_none() || facts.review_input(id) != input) {
            return Err(t!("终端有新输入或关闭条件已变化，已保留画面").into());
        }
        let terminal = run.map(|r| r.terminal.as_str());
        if crate::status::live_terminal(facts, session).map(|t| t.id.as_str()) != terminal
            || run.is_some_and(|r| {
                r.session != id || facts.agent_run(&r.terminal).as_ref() != Some(r)
            })
        {
            return Err(t!("这个会话的终端已变，请刷新后再验收").into());
        }
        let now = crate::content::now();
        if let Some(reason) = crate::status::review_refusal(facts, session, now) {
            return Err(reason);
        }
        if let Some(terminal) = terminal {
            self.edit_tabs(Edit::ClosePane {
                terminal: terminal.to_owned(),
            })?;
        }
        self.change_outcome(id, Outcome::Completed, now, not_ui!("用户操作"))
    }
    pub fn change_outcome(
        &mut self,
        id: &str,
        outcome: Outcome,
        at: u64,
        reason: &str,
    ) -> Result<(), String> {
        validate_outcome(&outcome)?;
        let session = self
            .agent_sessions
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or(t!("Agent 会话不存在"))?;
        if session.outcome != outcome {
            self.outcome_history.push(OutcomeChange {
                session: id.into(),
                before: session.outcome.clone(),
                after: outcome.clone(),
                at,
                reason: reason.into(),
            });
            let settled = outcome.settled();
            session.outcome = outcome;
            if settled {
                self.unpin_sessions(|s| s.id == id);
            }
        }
        Ok(())
    }
    /// Whether `expire_outcomes` would change anything, without a copy to change: the
    /// host asks after every commit, and copying a long-used workspace to find nothing
    /// due was a sixth of its work while an agent wrote (11-19).
    pub fn outcomes_due(&self, now: u64) -> bool {
        let due = |o: &Outcome| matches!(o, Outcome::Deferred { until, .. } if *until <= now);
        self.agent_sessions.iter().any(|s| due(&s.outcome)) || self.task_outcomes.values().any(due)
    }
    pub fn expire_outcomes(&mut self, now: u64) -> bool {
        let due: Vec<_> = self
            .agent_sessions
            .iter()
            .filter_map(|s| match s.outcome {
                Outcome::Deferred { until, .. } if until <= now => Some((s.id.clone(), until)),
                _ => None,
            })
            .collect();
        let mut changed = !due.is_empty();
        for (id, at) in due {
            self.change_outcome(&id, Outcome::Open, at, not_ui!("暂存到期"))
                .expect("collected session");
        }
        for (id, outcome) in &mut self.task_outcomes {
            if matches!(outcome,Outcome::Deferred{until,..} if *until <= now) {
                *outcome = Outcome::Open;
                self.outcome_versions.task_changed(id);
                changed = true;
            }
        }
        changed
    }
    /// Importing a log alone leaves terminal=None and never changes ownership.
    /// During a process scan, evidence for a different pane cannot displace a live owner.
    pub fn observe_agent(&mut self, mut observed: AgentSession) -> Result<(), String> {
        let prior = self.agent_sessions.iter().position(|s| {
            s.runtime == observed.runtime && s.cli_session_id == observed.cli_session_id
        });
        if prior.is_none() && observed.terminal.is_none() {
            self.append_unbound_agent(observed);
            return Ok(());
        }
        if let Some(index) = prior {
            let old = &self.agent_sessions[index];
            // Only a terminal still running holds it: one that exited (or is gone) while
            // the conversation stayed marked current must not keep a resume out of it.
            if observed.current
                && crate::status::live_terminal(self, old).is_some()
                && observed.terminal.is_some()
                && observed.terminal != old.terminal
            {
                // One duplicate spotted by a scan must not abort recognition of other sessions.
                if matches!(observed.binding, Some(Binding::Process | Binding::OpenFile)) {
                    return Ok(());
                }
                return Err(t!("同一 CLI 会话仍关联在另一个终端；先确认原关联结束").into());
            }
            observed.id = old.id.clone();
            observed.task = old.task.clone();
            observed.name = old.name.clone();
            observed.outcome = old.outcome.clone();
            observed.updated = old.updated.max(observed.updated);
            if observed.terminal.is_none() {
                observed.terminal = old.terminal.clone();
                observed.current = old.current;
                observed.binding = old.binding;
            }
        }
        if let Some(terminal_id) = &observed.terminal {
            let terminal = self
                .terminals
                .iter()
                .find(|t| &t.id == terminal_id)
                .ok_or(t!("终端不存在"))?;
            // Default only on the first proven association, not on moves/resumes.
            let first_binding = prior.is_none_or(|i| self.agent_sessions[i].terminal.is_none());
            if first_binding && observed.task.is_none() {
                observed.task = self.next_task_id(terminal_id).map(str::to_owned);
            }
            if observed.current {
                let newly_current = prior.is_none_or(|i| {
                    !self.agent_sessions[i].current
                        || self.agent_sessions[i].terminal.as_ref() != Some(terminal_id)
                });
                if newly_current && terminal.state == ProcessState::Running {
                    let recoveries: Vec<_> = self
                        .lost_agents
                        .iter()
                        .filter(|(_, session)| session.as_ref() == Some(&observed.id))
                        .map(|(id, _)| id.clone())
                        .collect();
                    for id in recoveries {
                        if &id == terminal_id || self.terminal_tab(&id).is_none() {
                            self.lost_agents.remove(&id);
                        } else {
                            // Leave an interrupted pane open as a shell, without suggesting
                            // a conversation already running somewhere else.
                            self.lost_agents.insert(id, None);
                        }
                    }
                }
                self.pending_tasks.remove(terminal_id);
                for old in &mut self.agent_sessions {
                    if old.terminal.as_ref() == Some(terminal_id) {
                        old.current = false;
                    }
                }
            }
        }
        let id = observed.id.clone();
        if let Some(index) = prior {
            self.agent_sessions[index] = observed.into();
        } else {
            self.agent_sessions.push(observed.into());
        }
        self.adopt_tab_name(&id);
        self.revision += 1;
        Ok(())
    }
    /// Adds a log-only observation whose runtime and CLI id have already been
    /// checked against this workspace. It cannot bind a terminal or name a tab.
    pub fn append_unbound_agent(&mut self, observed: AgentSession) -> usize {
        debug_assert!(observed.terminal.is_none());
        let position = self.agent_sessions.len();
        self.agent_sessions.push(observed.into());
        self.revision += 1;
        position
    }
    /// A name is kept once, on the conversation. A tab named before (or without) its
    /// Agent hands that name to the conversation it comes to hold alone, and stops
    /// keeping its own; tabs with several conversations or none keep theirs.
    pub fn adopt_tab_name(&mut self, session: &str) {
        let Some(s) = self.agent_sessions.iter().find(|s| s.id == session) else {
            return;
        };
        if !s.name.trim().is_empty() {
            return;
        }
        let Some(tab) = self
            .sole_session_tab(s)
            .filter(|t| !t.is_side() && !t.title.trim().is_empty())
            .map(|t| t.id.clone())
        else {
            return;
        };
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab) else {
            return;
        };
        let name = std::mem::take(&mut tab.title);
        if let Some(s) = self.agent_sessions.iter_mut().find(|s| s.id == session) {
            s.name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        }
    }
    /// Moves names pinned on tabs onto the conversation each holds alone; run once
    /// after loading a workspace saved before names had one owner.
    pub fn adopt_tab_names(&mut self) {
        // Builds up to 0.1.2 handed a side tab's default to the conversation it held,
        // so `fibo run` sessions were all 「Claude Code 的旁屏」; that was never a name.
        for s in &mut self.agent_sessions {
            if side_tab_default(&s.name) {
                s.name.clear();
            }
        }
        let ids: Vec<String> = self
            .agent_sessions
            .iter()
            .filter(|s| s.current)
            .map(|s| s.id.clone())
            .collect();
        for id in ids {
            self.adopt_tab_name(&id);
        }
    }
    pub fn edit(&mut self, edit: Edit) -> Result<(), String> {
        self.edit_with_snapshot(edit, None)
    }

    /// Review and conditional closure need live evidence. This read-only snapshot may
    /// omit archived sessions. Always apply edits to the full workspace.
    pub fn edit_with_snapshot(
        &mut self,
        edit: Edit,
        snapshot: Option<&Workspace>,
    ) -> Result<(), String> {
        // A todo receipt only authorizes a close for a session still
        // working on that exact decision. Reopening and closing invalidates it.
        let task_close = if let Edit::CloseTaskPane {
            task,
            task_version,
            run,
            ..
        } = &edit
        {
            let facts = snapshot.ok_or(t!("完成记录、运行的 Agent 或轮次已变化，已保留画面"))?;
            if facts.task_outcomes.get(task) != Some(&Outcome::Completed)
                || facts.task_outcome_version(task).as_ref() != Some(task_version)
                || facts
                    .current_agent(&run.terminal)
                    .and_then(|s| s.task.as_ref())
                    != Some(task)
            {
                return Err(t!("完成记录、运行的 Agent 或轮次已变化，已保留画面").into());
            }
            true
        } else {
            false
        };
        match edit {
            Edit::Settings(_) => return Err(t!("请更新 Fibo 后再改设置，现有设置已保留").into()),
            Edit::SetSetting(change) => self.settings = self.settings.changed(change)?,
            Edit::UpdateTask(task) => self.replace_task(task)?,
            Edit::EditTask { before, after } => self.edit_task(&before, after)?,
            Edit::TaskEvidence {
                task,
                criterion,
                evidence,
                attach,
            } => {
                self.edit_task_evidence(&task, &criterion, evidence, attach)?;
            }
            Edit::SnoozeSession { id, seen } => {
                return self.edit(Edit::SetOutcome {
                    id,
                    seen: Some(seen),
                    outcome: remind_in_an_hour(),
                });
            }
            Edit::SnoozeTask { id, seen } => {
                return self.edit(Edit::SetTaskOutcome {
                    id,
                    seen: Some(seen),
                    outcome: remind_in_an_hour(),
                });
            }
            Edit::CompleteLinkedTodo { id, session, seen } => {
                if !self
                    .session_todos(&session, crate::time::now())
                    .iter()
                    .any(|t| t.id == id)
                {
                    return Err(t!("待办刚被改过，请核对最新内容后再保存").into());
                }
                return self.edit(Edit::SetTaskOutcome {
                    id,
                    outcome: Outcome::Completed,
                    seen: Some(seen),
                });
            }
            Edit::SetTaskOutcome { id, outcome, seen } => {
                if !self.tasks.iter().any(|t| t.id == id) {
                    return Err(t!("待办不存在").into());
                }
                validate_outcome(&outcome)?;
                let now = self.task_outcomes.get(&id).cloned().unwrap_or_default();
                if seen.is_some_and(|seen| seen != now) {
                    return Err(t!("这个待办的结局刚被改过，看一眼再定").into());
                }
                if now != outcome {
                    self.outcome_versions.task_changed(&id);
                    if outcome.settled() {
                        self.unpin_sessions(|s| s.task.as_ref() == Some(&id));
                    }
                }
                self.stamp_task_closed(&id, &outcome);
                self.task_outcomes.insert(id, outcome);
            }
            Edit::SetPendingTask { terminal, task } => {
                if !self.terminals.iter().any(|t| t.id == terminal) {
                    return Err(t!("终端不存在").into());
                }
                if task
                    .as_ref()
                    .is_some_and(|id| !self.tasks.iter().any(|t| &t.id == id))
                {
                    return Err(t!("待办不存在").into());
                }
                self.pending_tasks.insert(terminal, task);
            }
            Edit::SaveSessionTask { session, task } => {
                if !self.agent_sessions.iter().any(|s| s.id == session) {
                    return Err(t!("会话不存在").into());
                }
                let task_id = task.id.clone();
                self.push_task(task)?;
                self.agent_sessions
                    .iter_mut()
                    .find(|s| s.id == session)
                    .unwrap()
                    .task = Some(task_id);
            }
            Edit::AddSpace(space) => {
                if self.spaces.iter().any(|s| s.id == space.id) {
                    return Err(t!("空间 ID 已存在").into());
                }
                if space.name.trim().is_empty() {
                    return Err(t!("空间名称不能为空").into());
                }
                self.spaces.push(space);
            }
            Edit::RenameSpace { id, seen, name } => {
                if name.trim().is_empty() {
                    return Err(t!("空间名称不能为空").into());
                }
                let space = self.space_mut(&id)?;
                if space.name != seen && space.name != name {
                    return Err(t!("空间名称刚被改过，请核对后再改名").into());
                }
                space.name = name;
            }
            Edit::SetSpaceDir { id, seen, cwd } => {
                let space = self.space_mut(&id)?;
                if space.cwd != seen && space.cwd != cwd {
                    return Err(t!("空间目录刚被改过，请核对后再选").into());
                }
                space.cwd = cwd;
            }
            Edit::AddTask(task) => self.push_task(task)?,
            Edit::NoteTask {
                space,
                title,
                description,
            } => self.add_task_from(
                Task {
                    id: uuid::Uuid::new_v4().to_string(),
                    space,
                    title,
                    description,
                    acceptance: vec![],
                    agent: self.settings.default_agent,
                },
                None,
            )?,
            Edit::AddTaskFrom { task, session } => self.add_task_from(task, session)?,
            Edit::AddTaskNote {
                task,
                session,
                text,
                done,
            } => self.add_task_note(task, session, text, done)?,
            Edit::SetTaskDue { task, due } => self.set_task_due(task, due)?,
            Edit::SetTaskStep {
                task,
                step,
                from,
                changes,
                ways,
            } => self.set_task_step(task, &step, from, changes, ways)?,
            Edit::RemoveTaskStep { task, step } => self.remove_task_step(task, step)?,
            edit @ (Edit::CreateTab { .. }
            | Edit::RenameTab { .. }
            | Edit::MoveTab { .. }
            | Edit::CloseTab { .. }
            | Edit::ClosePane { .. }
            | Edit::SplitPane { .. }
            | Edit::MovePane { .. }
            | Edit::ResizeDivider { .. }
            | Edit::ReplacePane { .. }) => self.edit_tabs(edit)?,
            Edit::DeleteSpace(SpaceRemoval { id, tabs }) => {
                if !self.spaces.iter().any(|s| s.id == id) {
                    return Err(t!("空间不存在").into());
                }
                let own = id == MANAGER_SPACE;
                if !own && self.shown_spaces().count() == 1 {
                    return Err(t!("至少要留一个空间").into());
                }
                let open = self
                    .tasks
                    .iter()
                    .filter(|t| t.space == id)
                    .filter(|t| {
                        !matches!(
                            self.task_outcomes.get(&t.id),
                            Some(Outcome::Completed | Outcome::Abandoned)
                        )
                    })
                    .count();
                if open > 0 {
                    return Err(t!(
                        "空间里还有 {open} 个没收尾的待办，先完成或放弃它们",
                        open,
                    ));
                }
                if !own && !self.space_quiet(&id) && self.attended_spaces() == 1 {
                    return Err(t!("其他空间都先不管了，先接着管一个").into());
                }
                if self.space_removal(&id).tabs != tabs {
                    return Err(t!("这个空间里的标签或画面刚变了，请再确认一次").into());
                }
                for terminal in tabs.into_values().flatten() {
                    self.lost_agents.remove(&terminal);
                }
                self.tabs.retain(|t| t.space != id);
                self.spaces.retain(|s| s.id != id);
                self.quiet_spaces.remove(&id);
                self.space_last_cwd.remove(&id);
            }
            Edit::SetSpaceQuiet { id, quiet } => {
                if !self.spaces.iter().any(|s| s.id == id) {
                    return Err(t!("空间不存在").into());
                }
                if quiet && !self.space_quiet(&id) && self.attended_spaces() == 1 {
                    return Err(t!("至少要留一个在管的空间").into());
                }
                if quiet {
                    self.quiet_spaces.insert(id);
                } else {
                    self.quiet_spaces.remove(&id);
                }
            }
            Edit::PinTerminal { id, pinned } => self.pin_terminal(&id, pinned)?,
            Edit::SeeTurn { session, turn } => self.see_turn(&session, turn)?,
            Edit::ContinueAfterQuota { session, turn, on } => {
                self.continue_after_quota(session, &turn, on, crate::time::now())?
            }
            Edit::StartTaskWhenDue { task, start } => {
                self.start_when_due(task, start, crate::time::now())?
            }
            Edit::StartMissedTask { task } => self.start_missed_task(&task, crate::time::now())?,
            Edit::ReviewBranch {
                parent,
                child,
                attach,
            } => {
                self.edit_review_branch(&parent, &child, attach)?;
            }
            Edit::SetOutcome { id, outcome, seen } => {
                if let Some(seen) = seen {
                    self.check_seen(&id, &seen)?;
                }
                self.change_outcome(&id, outcome, crate::content::now(), not_ui!("用户操作"))?;
            }
            Edit::CleanupSession { id, outcome, seen } => {
                let session = self.check_seen(&id, &seen)?;
                let at = crate::content::now();
                if !crate::status::can_cleanup_session(self, session, at) {
                    return Err(t!("这个会话现在不能清理，请刷新后再操作").into());
                }
                self.change_outcome(&id, outcome, at, not_ui!("用户操作"))?;
            }
            Edit::CompleteReview {} => return Err(t!("请更新 Fibo 后重新验收，已保留画面").into()),
            Edit::AcceptReview {
                id,
                seen,
                version,
                run,
                input,
            } => self.complete_review(
                snapshot.ok_or(t!("这个会话现在不能验收，请刷新后再操作"))?,
                &id,
                &seen,
                &version,
                run.as_ref(),
                input,
            )?,
            Edit::CloseCompleted {
                run,
                input,
                turn,
                failed_at,
                version,
            }
            | Edit::CloseTaskPane {
                run,
                input,
                turn,
                failed_at,
                version,
                ..
            } => {
                let changed = t!("完成记录、运行的 Agent 或轮次已变化，已保留画面");
                let facts = snapshot.ok_or(changed)?;
                let s = facts.current_agent(&run.terminal).ok_or(changed)?;
                let c = facts.content.get(&s.id).ok_or(changed)?;
                if (!task_close && s.outcome != Outcome::Completed)
                    || facts.session_outcome_version(&s.id).as_ref() != Some(&version)
                    || facts.current_turn(&s.id) != Some(turn.as_str())
                    || facts.agent_run(&run.terminal).as_ref() != Some(&run)
                    || crate::status::live_terminal(facts, s).is_none()
                    || c.failed_at() != failed_at
                    || (failed_at.is_none() && c.ended_turn().is_none())
                {
                    return Err(changed.into());
                }
                if facts.review_input(&s.id) != Some(input) {
                    return Err(t!("终端有新输入或关闭条件已变化，已保留画面").into());
                }
                if let Some(reason) = crate::status::close_refusal(facts, s) {
                    return Err(reason);
                }
                self.edit_tabs(Edit::ClosePane {
                    terminal: run.terminal,
                })?;
            }
            Edit::AssignTask { id, task } => {
                if task
                    .as_ref()
                    .is_some_and(|id| !self.tasks.iter().any(|t| &t.id == id))
                {
                    return Err(t!("待办不存在").into());
                }
                self.agent_sessions
                    .iter_mut()
                    .find(|s| s.id == id)
                    .ok_or(t!("Agent 会话不存在"))?
                    .task = task;
            }
            Edit::RenameSession { id, name } => {
                self.agent_sessions
                    .iter_mut()
                    .find(|s| s.id == id)
                    .ok_or(t!("Agent 会话不存在"))?
                    .name = name.split_whitespace().collect::<Vec<_>>().join(" ");
            }
        }
        self.revision += 1;
        Ok(())
    }
}

/// Whether `name` is a title a side tab was opened with: 「<CLI 或 终端> 的旁屏」 with an
/// optional number, in either language.
pub(super) fn side_tab_default(name: &str) -> bool {
    let name = name.trim();
    let base = match name.rsplit_once(' ') {
        Some((head, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => head,
        _ => name,
    };
    let Some(who) = (base.strip_suffix(not_ui!("的旁屏")))
        .or_else(|| base.strip_suffix(" side"))
        .map(str::trim_end)
    else {
        return false;
    };
    [not_ui!("终端"), "Terminal"].contains(&who)
        || crate::agent::Agent::all()
            .into_iter()
            .any(|a| a.name() == who)
}

#[cfg(test)]
mod cleanup_tests {
    use super::*;

    #[test]
    fn cleanup_rechecks_the_live_terminal_without_changing_explicit_outcome_edits() {
        let mut w = crate::sample::every_state();
        let id = "running";
        let pty = "pty-running";
        w.tabs.retain(|t| t.id != "tab-running");
        let session = w
            .agent_sessions
            .iter()
            .find(|s| s.id == id)
            .unwrap()
            .clone();
        assert!(w.terminal_tab(pty).is_none());
        let set_running = |w: &mut Workspace, state| {
            w.terminals.iter_mut().find(|t| t.id == pty).unwrap().state = state;
        };
        set_running(&mut w, ProcessState::Interrupted);
        let seen = w.seen_session(&session);
        let deferred = Outcome::Deferred {
            until: crate::content::now() + 3600,
            reason: "later".into(),
        };
        for outcome in [Outcome::Completed, Outcome::Abandoned, deferred] {
            let edit = Edit::CleanupSession {
                id: id.into(),
                outcome: outcome.clone(),
                seen: seen.clone(),
            };
            let mut recovered = w.clone();
            set_running(&mut recovered, ProcessState::Running);
            assert!(recovered.edit(edit.clone()).is_err());
            assert_eq!(
                recovered
                    .agent_sessions
                    .iter()
                    .find(|s| s.id == id)
                    .unwrap()
                    .outcome,
                Outcome::Open
            );
            let mut stopped = w.clone();
            stopped.edit(edit).unwrap();
            assert_eq!(
                stopped
                    .agent_sessions
                    .iter()
                    .find(|s| s.id == id)
                    .unwrap()
                    .outcome,
                outcome
            );
        }
        set_running(&mut w, ProcessState::Running);
        w.edit(Edit::SetOutcome {
            id: id.into(),
            outcome: Outcome::Completed,
            seen: Some(seen),
        })
        .unwrap();
    }
}
