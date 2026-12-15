//! Todos: detail, handoff bar, agent picker and the sidebar quick capture.
use super::*;

/// Todo editing: the open form, the sidebar quick capture and the Agent choice.
#[derive(Default)]
pub(super) struct TaskUi {
    pub(super) chosen_agent: Option<Agent>,
    /// The task whose 开始 is waiting for an Agent choice; true when it is "再开一个会话".
    pub(super) picking: Option<(String, bool)>,
    pub(super) last_agent: Option<Agent>,
    /// 「在新 worktree 里」: new work gets its own worktree; off until turned on, then
    /// kept for the next start (#600).
    pub(super) in_worktree: bool,
    pub(super) form: Option<Form>,
    /// One-line capture in the sidebar; the full form is its "展开".
    pub(super) quick_task: Option<(Entity<Field>, gpui::Subscription)>,
    pub(super) quick_save: Option<QuickSave>,
    /// The card open in the board's 待办 column, and what it held when it last closed.
    pub(super) board_quick: Option<super::board::BoardQuick>,
    /// The space a closed card's words were for.
    pub(super) board_draft_space: Option<String>,
    pub(super) board_draft: String,
    /// The sidebar's todo list starts folded; sessions come first.
    pub(super) todos_open: bool,
    /// The folded part of the todo list (搁着 and closed) is shown.
    pub(super) todos_folded_open: bool,
    /// Launches requested with a save, keyed by the exact edit that has to succeed.
    pub(super) start_after_save: std::collections::HashMap<RequestId, String>,
    /// Agent commands the login shell finds; None until asked, or when it cannot tell.
    pub(super) found: Option<HashSet<String>>,
    pub(super) probing: bool,
    /// Criteria whose older evidence is unfolded in the todo detail.
    pub(super) expanded: HashSet<String>,
    /// The criterion whose 「挂一条证据」 list is open.
    pub(super) attaching: Option<String>,
}
pub(super) struct QuickSave {
    pub(super) request: RequestId,
    task: Task,
    pub(super) waiting: bool,
}

impl TaskUi {
    pub(super) fn settle_start(&mut self, id: Option<&RequestId>, saved: bool) -> Option<String> {
        let task = self.start_after_save.remove(id?)?;
        saved.then_some(task)
    }

    fn discard_quick_save(&mut self) {
        // A save already in flight still starts if confirmed. An unknown
        // save has no live request once its draft is abandoned.
        if let Some(save) = self.quick_save.take()
            && !save.waiting
        {
            self.start_after_save.remove(&save.request);
        }
    }

    /// The login shell answered (or could not) for the commands `asked`. The asking is over
    /// either way, so the next one can start; true when the Agents changed meanwhile (plugins
    /// read again) and this answer is for a list that no longer holds: ask again.
    pub(super) fn probe_answered(
        &mut self,
        asked: &[String],
        now: &[String],
        found: Option<HashSet<String>>,
    ) -> bool {
        self.probing = false;
        if asked != now {
            return true;
        }
        self.found = found;
        false
    }
}
impl Workbench {
    /// What an Agent is handed for `task`, with this app's own `fibo` to write back with.
    pub(super) fn task_handoff(&self, task: &Task) -> String {
        // An attached host's Agent runs there: its own `fibo`, which its terminals already
        // point at their host (MOORING_RUNTIME).
        if let Some(program) = self.host.program() {
            let note = format!("{} todo note", shell_quote(&program));
            return self.workspace.task_handoff(task, &note);
        }
        let binary = std::env::current_exe().map(|exe| exe.with_file_name("fibo"));
        let runtime = self.store.socket().parent().map(Path::to_path_buf);
        let note = match (&binary, &runtime) {
            (Ok(binary), Some(runtime))
                if fibo_core::cli_entry::by_name_reaches(binary, runtime) =>
            {
                format!("{} todo note", fibo_core::cli_entry::NAME)
            }
            // The name isn't ours here, or this is a private host: say exactly which.
            (binary, runtime) => {
                let mut note = binary.as_ref().map_or("fibo todo note".into(), |b| {
                    format!("{} todo note", shell_quote(&b.display().to_string()))
                });
                if let Some(runtime) = runtime {
                    note.push_str(&format!(
                        " --runtime {}",
                        shell_quote(&runtime.display().to_string())
                    ));
                }
                note
            }
        };
        self.workspace.task_handoff(task, &note)
    }
    /// The line above a pane that Fibo is starting an Agent in for a task.
    pub(super) fn handoff_bar(
        &self,
        terminal: &str,
        task: &Task,
        state: crate::terminal::pane::HandoffState,
        cx: &Context<Self>,
    ) -> gpui::Div {
        use crate::terminal::pane::HandoffState;
        let terminal = terminal.to_owned();
        let agent = self
            .current_agent(&terminal)
            .map(|s| s.runtime)
            .unwrap_or(task.agent);
        let message = match state {
            HandoffState::Waiting => t!(
                "为待办「{title}」启动 {agent}，就绪后发送待办内容",
                title = &task.title,
                agent = agent.name()
            ),
            HandoffState::Placed => t!("已放入待办内容，检查后在 Agent 里按回车发送").to_owned(),
            HandoffState::Sending => t!("正在发送待办内容").to_owned(),
            HandoffState::NotReady => t!("Agent 还没准备好，内容没有发送").to_owned(),
            HandoffState::Missing => t!(
                "找不到 {agent} 命令，内容没有发送。先安装它或把它加进 PATH，再点「再试一次」",
                agent = agent.name()
            ),
        };
        let stuck = matches!(state, HandoffState::NotReady | HandoffState::Missing);
        let text = self.task_handoff(task);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(T::S6))
            .p(px(T::S6))
            .bg(T::color(T::todo()))
            .child(label(message).text_color(if stuck {
                Tone::Warn.ink()
            } else {
                T::color(T::secondary())
            }))
            .when(task.acceptance.is_empty(), |d| {
                let task = task.clone();
                d.child(label(t!("还没写验收标准")).text_color(Tone::Warn.ink()))
                    .child(button("handoff-criteria", t!("补写")).on_click(cx.listener(
                        move |this, _, window, cx| this.edit_task_form(&task, window, cx),
                    )))
            })
            .when(stuck, |d| {
                let retry = terminal.clone();
                d.child(
                    button("handoff-retry", t!("再试一次")).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(p) = this.layout.panes.get(&retry) {
                                p.update(cx, |p, cx| p.retry_handoff(cx));
                            }
                        },
                    )),
                )
            })
            .child(
                button(
                    "handoff-copy",
                    self.copy_label("handoff-copy", t!("复制内容")),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_text("handoff-copy", text.clone(), cx)
                })),
            )
            .child(button("handoff-dismiss", t!("收起")).on_click({
                let terminal = terminal.clone();
                cx.listener(move |this, _, _, cx| {
                    if let Some(p) = this.layout.panes.get(&terminal) {
                        p.update(cx, |p, cx| p.dismiss_handoff(cx));
                    }
                })
            }))
            .when(self.current_agent(&terminal).is_none(), |d| {
                d.child(
                    button("handoff-unlink", t!("不关联待办")).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if this.current_agent(&terminal).is_none() {
                                this.edit(
                                    Edit::SetPendingTask {
                                        terminal: terminal.clone(),
                                        task: None,
                                    },
                                    cx,
                                );
                            }
                        },
                    )),
                )
            })
    }
    /// 开始 asks which Agent first, unless the task already has a pane to return to.
    pub(super) fn ask_agent(&mut self, task: String, another: bool, cx: &mut Context<Self>) {
        if !another && self.workspace.task_terminal(&task).is_some() {
            self.launch(false, Some(task), cx);
            return;
        }
        self.tasks.picking = Some((task, another));
        cx.notify();
    }
    pub(super) fn choose_agent(&mut self, agent: Agent, cx: &mut Context<Self>) {
        let Some((task, another)) = self.tasks.picking.take() else {
            return;
        };
        self.tasks.last_agent = Some(agent);
        self.tasks.chosen_agent = Some(agent);
        let tab = self
            .workspace
            .tabs
            .iter()
            .find(|t| t.default_task.as_ref() == Some(&task))
            .map(|t| t.id.clone());
        let tab = tab.filter(|_| another);
        let split = tab.is_some();
        if let Some(tab) = tab {
            self.nav.tab = Some(tab);
            self.sync_panes(cx);
        }
        let worktree = self.worktree_wanted_for_task(&task, cx);
        self.launch_in_slot(
            Launch {
                split,
                task: Some(task),
                another,
                worktree: worktree.then(Default::default),
                ..Launch::default()
            },
            cx,
        );
    }
    pub(super) fn agent_picker(&self, task: &str, cx: &Context<Self>) -> Option<gpui::Div> {
        if self.tasks.picking.as_ref().map(|(t, _)| t.as_str()) != Some(task) {
            return None;
        }
        let first = self
            .tasks
            .last_agent
            .unwrap_or(self.workspace.settings.default_agent);
        let order =
            std::iter::once(first).chain(Agent::all().into_iter().filter(move |a| *a != first));
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(T::S4))
            .px(px(T::S8))
            .pb(px(T::S6))
            .child(
                // On the board the card it opens on already says which todo.
                label(if self.nav.overview() {
                    t!("用哪个 Agent").to_owned()
                } else {
                    t!(
                        "「{title}」用哪个 Agent",
                        title = self
                            .workspace
                            .tasks
                            .iter()
                            .find(|t| t.id == task)
                            .map(|t| fibo_core::content::short(&t.title, 12))
                            .unwrap_or_default()
                    )
                })
                .text_size(px(T::META)),
            );
        for agent in order {
            row = row.child(
                button(
                    gpui::SharedString::from(format!("pick-{}-{task}", agent.executable())),
                    agent.name(),
                )
                .h(px(T::ICON_HEIGHT))
                .px(px(T::S6))
                .text_size(px(T::META))
                .when(agent == first, |b| {
                    b.bg(T::color(T::accent()))
                        .text_color(T::color(T::on_accent()))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.choose_agent(agent, cx)
                })),
            );
        }
        row = row.children(self.worktree_switch_for_task(task, cx));
        let plain = task.to_owned();
        // On the board only: the sidebar's todo list stays as it was.
        row = row.when(self.nav.overview(), |row| {
            row.child(
                button(
                    gpui::SharedString::from(format!("pick-plain-{task}")),
                    t!("普通终端"),
                )
                .h(px(T::ICON_HEIGHT))
                .px(px(T::S6))
                .text_size(px(T::META))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.tasks.picking = None;
                    if let Some(t) = this.workspace.tasks.iter().find(|t| t.id == plain) {
                        this.nav.space = t.space.clone();
                    }
                    this.launch(false, None, cx);
                })),
            )
        });
        Some(
            row.child(
                button(
                    gpui::SharedString::from(format!("pick-cancel-{task}")),
                    t!("取消"),
                )
                .h(px(T::ICON_HEIGHT))
                .px(px(T::S6))
                .text_size(px(T::META))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.tasks.picking = None;
                    cx.notify();
                })),
            ),
        )
    }
    /// Writing a todo happens where you asked: on the board there, in the column here.
    pub(super) fn show_quick_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.nav.overview() {
            self.overview.closed_only = false;
            self.overview.show_closed = false;
            self.overview.show_hidden = false;
            self.nav.task_detail = None;
            self.open_board_quick(window, cx);
            return;
        }
        self.tasks.todos_open = true;
        self.tasks.discard_quick_save();
        self.tasks.form = None;
        self.nav.task_detail = None;
        self.sync_panes(cx);
        let field = cx.new(|cx| Field::new(t!("要做什么（回车保存，Esc 取消）"), "", cx).compact());
        let subscription = cx.subscribe(&field, |this, _, event, cx| match event {
            crate::ui::field::FieldEvent::Submit => this.save_quick_task(false, cx),
            crate::ui::field::FieldEvent::Cancel => this.cancel_quick_task(cx),
            crate::ui::field::FieldEvent::ClickOut => {}
        });
        window.focus(&field.focus_handle(cx), cx);
        self.tasks.quick_task = Some((field, subscription));
        cx.notify();
    }
    fn cancel_quick_task(&mut self, cx: &mut Context<Self>) {
        self.tasks.quick_task = None;
        self.tasks.discard_quick_save();
        self.restore_shown_focus(cx);
        cx.notify();
    }
    /// Only the title is needed to capture; the space and Agent come from where you are.
    pub(super) fn save_quick_task(&mut self, start: bool, cx: &mut Context<Self>) {
        if self
            .tasks
            .quick_save
            .as_ref()
            .is_some_and(|save| save.waiting)
        {
            return;
        }
        let Some((field, _)) = &self.tasks.quick_task else {
            return;
        };
        let title = field.read(cx).text.trim().to_owned();
        if title.is_empty() {
            self.error = Some(t!("先写要做什么").into());
            cx.notify();
            return;
        }
        if let Some(save) = &self.tasks.quick_save
            && save.task.title == title
        {
            // A reply was lost. The same request settles the original save.
            self.request(
                Request::Edit {
                    request: Some(save.request.clone()),
                    edit: Edit::AddTask(save.task.clone()),
                },
                cx,
            );
            return;
        }
        self.tasks.discard_quick_save();
        let task = Task {
            id: id(),
            space: self.nav.space.clone(),
            title,
            description: String::new(),
            acceptance: vec![],
            agent: self.workspace.settings.default_agent,
        };
        let request = self.edit_maybe_start_task(Edit::AddTask(task.clone()), start, cx);
        self.tasks.quick_save = Some(QuickSave {
            request,
            task,
            waiting: true,
        });
    }

    /// Returns whether an uncertain save still owns its eventual launch.
    pub(super) fn settle_quick_save(
        &mut self,
        id: Option<&RequestId>,
        confirmed: bool,
        unknown: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(save) = self
            .tasks
            .quick_save
            .as_mut()
            .filter(|save| Some(&save.request) == id)
        else {
            return false;
        };
        if unknown {
            save.waiting = false;
            return true;
        }
        let save = self.tasks.quick_save.take().unwrap();
        if confirmed
            && self
                .tasks
                .quick_task
                .as_ref()
                .is_some_and(|(field, _)| field.read(cx).text.trim() == save.task.title)
        {
            self.tasks.quick_task = None;
        }
        false
    }
    pub(super) fn expand_quick_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .tasks
            .quick_save
            .as_ref()
            .is_some_and(|save| save.waiting)
        {
            return;
        }
        self.tasks.discard_quick_save();
        let title = self
            .tasks
            .quick_task
            .take()
            .map(|(f, _)| f.read(cx).text.clone())
            .unwrap_or_default();
        self.show_form(FormKind::Task, window, cx);
        if let Some(field) = self.tasks.form.as_ref().and_then(|f| f.fields.first()) {
            field.update(cx, |f, cx| {
                f.set_text(&title);
                cx.notify();
            });
        }
    }
    pub(super) fn quick_task_row(&self, cx: &Context<Self>) -> Option<gpui::Div> {
        let (field, _) = self.tasks.quick_task.as_ref()?;
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(T::S6))
                .px(px(T::S8))
                .pb(px(T::S8))
                .child(field.clone())
                .child(
                    div()
                        .flex()
                        .gap(px(T::S4))
                        .child(
                            button("quick-save-start", t!("保存并开始"))
                                .h(px(T::ICON_HEIGHT))
                                .px(px(T::S6))
                                .text_size(px(T::META))
                                .bg(T::color(T::accent()))
                                .text_color(T::color(T::on_accent()))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.save_quick_task(true, cx)),
                                ),
                        )
                        .child(
                            button("quick-save", t!("保存"))
                                .h(px(T::ICON_HEIGHT))
                                .px(px(T::S6))
                                .text_size(px(T::META))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.save_quick_task(false, cx)),
                                ),
                        )
                        .child(
                            button("quick-expand", t!("展开"))
                                .h(px(T::ICON_HEIGHT))
                                .px(px(T::S6))
                                .text_size(px(T::META))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.expand_quick_task(window, cx)
                                })),
                        )
                        .child(
                            button("quick-cancel", t!("取消"))
                                .h(px(T::ICON_HEIGHT))
                                .px(px(T::S6))
                                .text_size(px(T::META))
                                .on_click(cx.listener(|this, _, _, cx| this.cancel_quick_task(cx))),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod save_tests {
    use super::*;

    #[test]
    fn only_the_matching_confirmed_save_can_launch_its_task() {
        let mut ui = TaskUi::default();
        let first = RequestId::fresh();
        let second = RequestId::fresh();
        let unrelated = RequestId::fresh();
        ui.start_after_save.insert(first.clone(), "first".into());
        ui.start_after_save.insert(second.clone(), "second".into());
        assert_eq!(ui.settle_start(Some(&unrelated), true), None);
        assert_eq!(ui.settle_start(Some(&unrelated), false), None);
        assert_eq!(ui.settle_start(None, true), None);
        assert_eq!(
            ui.settle_start(Some(&second), true).as_deref(),
            Some("second")
        );
        assert_eq!(ui.settle_start(Some(&first), false), None);
        assert_eq!(ui.settle_start(Some(&first), true), None);
        assert_eq!(ui.settle_start(Some(&second), true), None);
    }
}
