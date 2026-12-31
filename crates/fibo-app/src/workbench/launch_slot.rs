//! Starting a terminal in a new tab, a split or a lost pane's place.
use super::*;

pub(super) struct ReplyBranch {
    pub(super) space: String,
    pub(super) cwd: String,
    pub(super) agent: Agent,
    pub(super) draft: String,
}

/// A confirmed task start may finish after another editor or tab took over.
pub(super) struct TaskLaunch {
    task: String,
    title: String,
    agent: Agent,
    location: Origin,
}

struct Origin {
    page: nav::SavedPage,
    focused: Option<String>,
}

impl TaskLaunch {
    fn capture(w: &Workbench, task: &Task, agent: Agent) -> Self {
        Self {
            task: task.id.clone(),
            title: task.title.clone(),
            agent,
            location: Origin::here(w),
        }
    }
}

impl Origin {
    fn here(w: &Workbench) -> Self {
        Self {
            page: w.nav.page(),
            focused: w.nav.focused.clone(),
        }
    }

    fn still_here(&self, w: &Workbench) -> bool {
        self.page == w.nav.page()
            && self.focused == w.nav.focused
            && w.tasks.quick_task.is_none()
            && w.tasks.form.is_none()
            && w.tasks.board_quick.is_none()
            && w.hosts.showing.is_none()
            && !w.undrawn()
            && w.peek.is_none()
            && w.settings.is_none()
            && w.diagnostics.is_none()
            && !w.search.is_open()
    }
}

/// Kept outside Workspace: a refresh may announce the pane before the write returns.
pub(super) struct Opening {
    origin: Origin,
    pub(super) terminal: String,
    pub(super) beside: Option<(String, Axis)>,
    pub(super) pane: Entity<Pane>,
}

impl Opening {
    pub(super) fn placeholder(&self) -> gpui::Div {
        div().size_full().child(self.pane.clone())
    }
}

impl Workbench {
    pub(super) fn opening_here(&self) -> Option<&Opening> {
        self.layout
            .opening
            .as_ref()
            .filter(|o| o.origin.still_here(self))
    }

    /// A command in flight during a plugin refresh or a host restart is stale,
    /// even when the new declaration has the same key and executable.
    pub(super) fn agent_answer(
        &self,
        instance: Option<&str>,
        revision: u64,
        result: std::io::Result<(String, Vec<String>)>,
    ) -> std::io::Result<(String, Vec<String>)> {
        if instance != self.store.instance() {
            return Err(std::io::Error::other(t!(
                "后台连接已更换，请重新打开后再试"
            )));
        }
        if revision != self.host.agent_revision() {
            return Err(std::io::Error::other(t!("Agent 声明已更新，请重新选择")));
        }
        result
    }

    pub(super) fn launch(&mut self, split: bool, task: Option<String>, cx: &mut Context<Self>) {
        self.launch_in_slot(
            Launch {
                split,
                task,
                ..Launch::default()
            },
            cx,
        );
    }

    pub(super) fn launch_reply_branch(&mut self, branch: ReplyBranch, cx: &mut Context<Self>) {
        // A queued ordinary launch has no place for the reply's identity or contents.
        if self.store.busy() {
            self.error = Some(t!("正在处理其他操作，稍后再开支线").into());
            cx.notify();
            return;
        }
        self.launch_in_slot_with_branch(Launch::default(), Some(branch), cx);
    }

    pub(super) fn launch_in_slot(&mut self, mut launch: Launch, cx: &mut Context<Self>) {
        let agent = self.tasks.chosen_agent.take().or(launch.agent.take());
        let run = self.layout.pending_command.take().or(launch.run.take());
        let beside = self.layout.split_target.take().or(launch.beside.take());
        if self.store.busy() {
            // The picks wait with the launch they were made for, not in the window.
            (launch.agent, launch.run, launch.beside) = (agent, run, beside);
            if self.host.attached()
                && (agent.is_some() || launch.task.is_some() || launch.resume.is_some())
            {
                launch.agent_instance = Some(self.store.instance().unwrap_or_default().to_owned());
            }
            self.store.admit_launch(&launch);
            return;
        }
        self.tasks.chosen_agent = agent;
        self.layout.pending_command = run;
        self.layout.split_target = beside;
        self.launch_in_slot_with_branch(launch, None, cx);
        // One that showed a terminal already open took none: they must not reach the next.
        self.tasks.chosen_agent = None;
        self.layout.pending_command = None;
        self.layout.split_target = None;
    }

    fn launch_in_slot_with_branch(
        &mut self,
        launch: Launch,
        branch: Option<ReplyBranch>,
        cx: &mut Context<Self>,
    ) {
        if !self.store.admit_launch(&launch) {
            return;
        }
        let Launch {
            mut split,
            task: task_id,
            replace,
            another,
            worktree,
            resume,
            agent_instance,
            ..
        } = launch;
        // A queued ordinary start may resume after a peer's workspace already arrived.
        // Reuse its terminal before deciding to split a tab or start another one.
        if !another
            && !split
            && resume.is_none()
            && let Some(task) = task_id.as_deref()
            && let Some(terminal) = self.workspace.task_terminal(task)
        {
            let id = terminal.id.clone();
            if let Some(tab) = self.workspace.terminal_tab(&id) {
                self.nav.space = tab.space.clone();
                self.nav.tab = Some(tab.id.clone());
                self.nav.focused = Some(id);
                self.go(Navigate::Terminal, cx);
                return;
            }
        }
        if replace.is_none() {
            if let Some(space) = resume
                .as_ref()
                .and_then(|r| {
                    self.workspace
                        .agent_sessions
                        .iter()
                        .find(|s| s.id == r.session)
                })
                .and_then(|s| self.workspace.session_space(s))
            {
                self.nav.space = space.to_owned();
            }
            if let Some(task) = task_id
                .as_ref()
                .and_then(|id| self.workspace.tasks.iter().find(|t| &t.id == id))
            {
                self.nav.space = task.space.clone();
            }
            self.nav.task_detail = None;
        }
        let previous = replace
            .as_ref()
            .and_then(|id| self.workspace.terminals.iter().find(|t| &t.id == id))
            .cloned();
        if replace.is_some()
            && !previous
                .as_ref()
                .is_some_and(|t| t.state == ProcessState::Interrupted)
        {
            return;
        }
        if !split
            && let Some(task_id) = &task_id
            && let Some(tab) = self
                .workspace
                .tabs
                .iter()
                .find(|t| t.default_task.as_ref() == Some(task_id))
        {
            self.nav.tab = Some(tab.id.clone());
            if resume.is_none() {
                self.sync_panes(cx);
            }
            split = true;
        }
        let source = self
            .layout
            .split_target
            .take_if(|_| branch.is_none())
            .or_else(|| {
                if !split {
                    return None;
                }
                self.nav
                    .focused
                    .clone()
                    .filter(|id| {
                        self.workspace
                            .terminal_tab(id)
                            .is_some_and(|t| Some(&t.id) == self.nav.tab.as_ref())
                    })
                    .or_else(|| {
                        self.nav
                            .tab
                            .as_ref()
                            .and_then(|id| self.workspace.tab_terminals(id).first().cloned())
                    })
                    .map(|id| (id, Axis::Right))
            });
        let Some(space) = self
            .workspace
            .spaces
            .iter()
            .find(|s| {
                s.id == previous
                    .as_ref()
                    .map(|t| &t.space)
                    .or_else(|| branch.as_ref().map(|branch| &branch.space))
                    .unwrap_or(&self.nav.space)
                    .as_str()
            })
            .cloned()
        else {
            return;
        };
        let (agent, pending) = if branch.is_some() {
            (None, None)
        } else {
            (
                self.tasks.chosen_agent.take(),
                self.layout.pending_command.take(),
            )
        };
        let new_work = replace.is_none() && resume.is_none();
        let resuming = resume.as_ref().map(|r| r.session.clone());
        let pending_cwd = pending.as_ref().map(|(_, cwd)| cwd.clone());
        let task = task_id
            .as_ref()
            .and_then(|id| self.workspace.tasks.iter().find(|t| &t.id == id));
        let new_tab = !split && previous.is_none();
        // Ordinary task starts use the host's task slot, including splits in an old tab.
        // Their words still go through the terminal after it can receive them.
        let guarded_agent = if new_work && !another {
            task.map(|t| agent.unwrap_or(t.agent))
        } else {
            None
        };
        let origin = task
            .zip(guarded_agent)
            .map(|(task, agent)| TaskLaunch::capture(self, task, agent));
        // A plugin action wins over a stray pick, but never over a task.
        let picked = branch
            .as_ref()
            .map(|b| b.agent)
            .or_else(|| task.map(|t| agent.unwrap_or(t.agent)))
            .or_else(|| agent.filter(|_| pending.is_none()));
        let remote = resume
            .as_ref()
            .map(|r| r.start.agent)
            .or(picked)
            .filter(|_| self.host.attached());
        let owner = remote.map(|_| {
            agent_instance.unwrap_or_else(|| self.store.instance().unwrap_or_default().to_owned())
        });
        let revision = self.host.agent_revision();
        let handoff = task
            .filter(|_| resume.is_none())
            .map(|t| self.task_handoff(t));
        let mut start = if resume.is_some() || remote.is_some() {
            None
        } else if let Some(b) = &branch {
            Some(b.agent.command())
        } else {
            start_command(agent, task, pending.as_ref().map(|(c, _)| c.as_str())).map(|s| s.0)
        };
        let command = resume
            .as_ref()
            .and_then(|r| r.command.as_deref())
            .or_else(|| guarded_agent.and(start.as_deref()));
        let argv = launch_argv(self.host.shell(), command);
        let mut tab = if split {
            let tab = match replace.as_deref() {
                Some(previous) => self.workspace.terminal_tab(previous),
                None => self
                    .workspace
                    .tabs
                    .iter()
                    .find(|t| Some(&t.id) == self.nav.tab.as_ref()),
            };
            let Some(tab) = tab.cloned() else {
                return;
            };
            tab
        } else {
            let title = String::new();
            Tab {
                id: id(),
                space: space.id.clone(),
                default_task: task_id.clone(),
                title,
                layout: None,
            }
        };
        let terminal = id();
        // Where the pane goes, as one operation the host applies to its layout then.
        let replaced = replace.clone();
        let place = if let Some(old) = replace {
            if !tab
                .layout
                .as_mut()
                .is_some_and(|l| l.replace(&old, &terminal))
            {
                return;
            }
            Edit::ReplacePane {
                old,
                new: terminal.clone(),
            }
        } else if let Some(tree) = &mut tab.layout {
            let Some((target, axis)) = source.clone() else {
                return;
            };
            if !tree.split(&target, terminal.clone(), axis) {
                return;
            }
            let (terminal, before, share, forced) = (terminal.clone(), false, 5000, true);
            Edit::SplitPane {
                target,
                terminal,
                axis,
                before,
                share,
                forced,
            }
        } else {
            tab.layout = Some(Layout::Leaf(terminal.clone()));
            Edit::CreateTab { tab: tab.clone() }
        };
        let task_cwd = task_id
            .as_ref()
            .and_then(|id| self.workspace.tasks.iter().find(|t| &t.id == id))
            .and_then(|t| self.workspace.spaces.iter().find(|s| s.id == t.space))
            .map(|s| s.cwd.clone());
        // A plain new tab follows the focused pane of the current tab, like a split does.
        let inherit = source.as_ref().map(|(id, _)| id.clone()).or_else(|| {
            let tab = self.nav.tab.as_ref().filter(|_| previous.is_none())?;
            let panes = self.workspace.tab_terminals(tab);
            self.nav
                .focused
                .clone()
                .filter(|id| panes.contains(id))
                .or_else(|| panes.first().cloned())
        });
        let inherited = inherit
            .as_ref()
            .and_then(|id| self.workspace.terminals.iter().find(|t| &t.id == id))
            .filter(|t| t.space == space.id);
        // The space's own folder, else where its terminals last were, else the folder
        // worked in last anywhere (core decides).
        let home = self.host.home();
        let space_dir = self.workspace.space_start(&space.id, home.as_deref());
        let cwd = resume
            .as_ref()
            .map(|r| r.cwd.clone())
            .or(task_cwd)
            .or(pending_cwd.clone())
            .unwrap_or_else(|| {
                previous
                    .map(|t| t.cwd)
                    .or_else(|| inherited.map(|t| t.cwd.clone()))
                    .unwrap_or_else(|| space_dir.clone())
            });
        // Its own worktree only for new work, use the task title when available.
        let mut worktree = worktree.filter(|_| new_work && pending_cwd.is_none());
        if let Some(start) = &mut worktree
            && start.name.is_empty()
        {
            start.name = match task {
                Some(t) => t.title.clone(),
                None => fibo_core::new_worktree::random_name(),
            };
        }
        // The worktree action is offered for this space's repository. A shell in
        // another checkout (or one which has since run cd) must not redirect the
        // Git write. A vanished repository should fail, not fall back to home.
        let cwd = match &branch {
            Some(branch) => branch.cwd.clone(),
            None if worktree.is_some() => self.workspace.space_start_dir(&space.id).to_owned(),
            // Only the host can check a resumed conversation's original directory.
            None if resuming.is_some() => cwd,
            None => usable_cwd(&self.host, [cwd, space_dir]),
        };
        let cwd_source = inherited
            .filter(|_| worktree.is_none())
            .filter(|t| t.state == ProcessState::Running)
            .filter(|_| branch.is_none() && task_id.is_none() && resuming.is_none())
            .map(|t| t.id.clone());
        // The conversation it resumes is the one this terminal runs: the host is told, for a
        // CLI whose command line it reads no conversation from (OpenCode).
        let resumed = resume.map(|r| r.start);
        let mut request = Request::Launch {
            id: terminal.clone(),
            space: space.id,
            argv,
            cwd,
            cols: 100,
            rows: 30,
            scheme: crate::ui::theme::Theme::scheme(),
            colors: crate::lifecycle::host_colors(),
            start: resumed.or(guarded_agent.map(|agent| AgentStart::new(agent, None))),
        };
        let tab_id = tab.id.clone();
        // New work brings the space back. Showing an interrupted pane or a closed conversation
        // restores it by itself, which is only looking until you type.
        if new_work && guarded_agent.is_none() {
            self.work_began_in_space(&tab.space, cx);
        }
        let direct = self.host.attached()
            && new_work
            && task_id.is_none()
            && worktree.is_none()
            && branch.is_none()
            && remote.is_none()
            && start.is_none();
        if direct {
            self.layout.opening = Some(Opening {
                origin: Origin::here(self),
                terminal: terminal.clone(),
                beside: source,
                pane: cx.new(|cx| {
                    Pane::opening(
                        self.store.socket(),
                        &terminal,
                        self.store.workspace_instance(),
                        cx,
                    )
                }),
            });
            self.nav.pending_focus = true;
        }
        self.begin_busy(None, cx);
        let spaces =
            (!direct && new_tab && branch.is_none()).then(|| self.workspace.spaces.clone());
        let sent = self.store.instance().map(str::to_owned);
        let host = self.host.clone();
        cx.spawn(async move |this, cx| {
            // Resolve before making a worktree or opening a shell. Only this
            // workbench's own launch and pane ever receive the resolved line.
            if let Some(agent) = remote {
                let resume = resuming.clone();
                let instance = owner.clone().unwrap_or_default();
                let resolved = cx
                    .background_spawn(async move { host.agent_command(&instance, agent, resume) })
                    .await;
                let Ok(Some((command, invocation))) = this.update(cx, |this, cx| {
                    match this.agent_answer(owner.as_deref(), revision, resolved) {
                        Ok(answer) => Some(answer),
                        Err(e) => {
                            this.end_busy();
                            this.error = Some(t!("没能启动：{e}", e));
                            this.run_waiting(cx);
                            None
                        }
                    }
                }) else {
                    return;
                };
                if let Request::Launch {
                    argv,
                    start: Some(_),
                    ..
                } = &mut request
                {
                    *argv = invocation;
                }
                if resuming.is_none() {
                    start = Some(command);
                }
            }
            let Ok(job) = this.update(cx, |this, cx| {
                cx.background_spawn(this.store.launch(
                    cwd_source,
                    worktree,
                    spaces,
                    request,
                    place,
                    task_id,
                    (direct || guarded_agent.is_some()).then(|| tab_id.clone()),
                    direct,
                    owner.clone(),
                ))
            }) else {
                return;
            };
            let (instance, reply, sync_error, stream) = job.await;
            let _ = this.update(cx, |this, cx| {
                this.end_busy();
                let follow = !direct || this.opening_here().is_some();
                if direct && follow {
                    this.nav.pending_focus = true;
                }
                match reply {
                    Ok(Reply::Workspace(w))
                        if this
                            .store
                            .observe_receipt(sent.as_deref(), instance.as_deref()) =>
                    {
                        let run = origin.as_ref().and_then(|_| w.agent_run(&terminal));
                        this.apply_host_workspace(instance.as_deref(), w, cx);
                        if new_work && this.hosts.embedded {
                            cx.emit(super::hosts::HostEvent::WorkBegan);
                        }
                        if remote.is_some() && revision != this.host.agent_revision() {
                            this.error = Some(
                                t!("终端已打开，但 Agent 声明已更新，请先核对启动结果").into(),
                            );
                            this.run_waiting(cx);
                            return;
                        }
                        if direct {
                            let opening = this.layout.opening.take().filter(|o| {
                                o.terminal == terminal && o.pane.read(cx).terminal_id() == terminal
                            });
                            let Some(opening) = opening.filter(|_| {
                                follow
                                    && this
                                        .workspace
                                        .terminal_tab(&terminal)
                                        .is_some_and(|t| t.id == tab_id)
                            }) else {
                                this.sync_panes(cx);
                                if this.store.behind(this.workspace.revision) {
                                    this.sync(cx);
                                }
                                this.run_waiting(cx);
                                return;
                            };
                            // Keep the placeholder's input method and focus through READY.
                            let pane = opening.pane;
                            pane.update(cx, |p, cx| {
                                p.connect_opening(instance.as_deref(), stream, cx)
                            });
                            Self::adopt_pane(&pane, cx);
                            this.layout.panes.insert(terminal.clone(), pane);
                        }
                        if branch.is_some() {
                            this.search.hide();
                            this.overview.here = None;
                        }
                        if let Some(session) = resuming {
                            this.resuming.resumed.insert(session, terminal.clone());
                            this.refresh_resumes();
                        }
                        let destination = this.reveal_launch(
                            tab_id,
                            &terminal,
                            branch.is_some(),
                            origin.as_ref(),
                            run,
                            cx,
                        );
                        // Starting new work here is an explicit use of its new terminal.
                        if new_work
                            && !direct
                            && this.host.attached()
                            && let Some(pane) = &destination
                        {
                            pane.update(cx, |pane, cx| pane.take_input(Vec::new(), cx));
                        }
                        if let Some(old) = &replaced {
                            this.ring_landing_again(old, &terminal, cx);
                        }
                        if let Some(branch) = branch {
                            // A remote launch may fall back to another directory. Trust the
                            // host's actual launch result before placing any quoted text.
                            if this.workspace.terminals.iter().any(|t| {
                                t.id == terminal && t.cwd == branch.cwd && t.space == branch.space
                            }) {
                                if let (Some(pane), Some(command)) = (&destination, start) {
                                    pane.update(cx, |pane, cx| {
                                        pane.start_reply_draft(
                                            branch.agent,
                                            command,
                                            branch.draft,
                                            owner,
                                            cx,
                                        )
                                    });
                                }
                            } else {
                                this.error = Some(t!("原会话目录已不可用，支线草稿未放入").into());
                                cx.notify();
                            }
                        } else if let (Some(command), Some(pane)) = (start, &destination) {
                            pane.update(cx, |pane, cx| {
                                pane.start_agent(
                                    picked,
                                    command,
                                    handoff,
                                    guarded_agent.is_some(),
                                    owner,
                                    cx,
                                )
                            });
                        }
                        if this.store.behind(this.workspace.revision) {
                            this.sync(cx);
                        }
                    }
                    Ok(Reply::Workspace(_)) => {
                        if remote.is_some() {
                            this.error = Some(t!("后台连接已更换，请重新打开后再试").into());
                        }
                        this.sync(cx);
                    }
                    Ok(_) => {
                        if let Some(e) = sync_error {
                            this.error =
                                Some(t!("终端已打开，工作区刷新失败，请核对启动结果（{e}）", e));
                            this.sync(cx);
                        } else {
                            this.error =
                                Some(t!("后台没有回话，Agent 可能没启动；再点一次试试").into())
                        }
                    }
                    Err(error)
                        if remote.is_some() && error.kind() == std::io::ErrorKind::Interrupted =>
                    {
                        this.error = Some(t!("不确定是否成功：等回复时断开了（{error}）", error));
                    }
                    Err(e) => this.error = Some(t!("没能启动：{e}", e)),
                }
                if this.layout.opening.take().is_some() {
                    this.sync_panes(cx);
                }
                this.run_waiting(cx);
            });
        })
        .detach();
    }

    pub(super) fn reveal_launch(
        &mut self,
        tab_id: String,
        terminal: &str,
        branch: bool,
        origin: Option<&TaskLaunch>,
        run: Option<AgentRun>,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Pane>> {
        if let Some(origin) = origin {
            let w = &self.workspace;
            // Until the first binding the host records the requested Agent on
            // this fresh terminal. A tab default alone is not evidence of a run.
            let same_agent = match (w.current_agent(terminal), run) {
                (Some(s), Some(run)) => {
                    s.runtime == origin.agent
                        && w.session_run(s) == Some(run)
                        && live_terminal(w, s).is_some()
                }
                (None, None) => w
                    .agent_starts
                    .get(terminal)
                    .is_some_and(|s| s.agent == origin.agent && s.resume.is_none()),
                _ => false,
            };
            let existing = self.layout.panes.get(terminal);
            let same_target = same_agent
                && existing.is_none_or(|p| p.read(cx).handoff_state().is_none())
                && w.terminal_tab(terminal).is_some_and(|t| t.id == tab_id)
                && w.terminal_task(terminal)
                    .is_some_and(|t| t.id == origin.task);
            if !same_target || !origin.location.still_here(self) {
                // Never create a hidden writer. An existing pane can finish the
                // original handoff without claiming the keyboard or changing tabs.
                if same_target
                    && !self.undrawn()
                    && self.hosts.showing.is_none()
                    && let Some(pane) = existing
                {
                    return Some(pane.clone());
                }
                let message = t!(
                    "已为「{title}」打开终端，内容未放入。请核对原窗格后选择「放入待办」",
                    title = &origin.title
                );
                if self.undrawn()
                    || self.hosts.showing.is_some()
                    || self.settings.is_some()
                    || self.diagnostics.is_some()
                {
                    self.error = Some(message);
                    self.unsure = None;
                } else {
                    self.show_toast(message, None, true, cx);
                }
                return None;
            }
        }
        if let Some(tab) = self.workspace.tabs.iter().find(|t| t.id == tab_id) {
            self.nav.space = tab.space.clone();
        }
        self.nav.tab = Some(tab_id);
        self.nav.zoomed = None;
        self.layout.menu = None;
        self.nav.focused = Some(terminal.to_owned());
        let route = if branch {
            Navigate::Terminal
        } else {
            Navigate::LaunchReceipt
        };
        self.go(route, cx);
        self.layout.panes.get(terminal).cloned()
    }
}

#[cfg(all(test, feature = "visual-test"))]
#[path = "launch_slot_tests.rs"]
mod tests;
