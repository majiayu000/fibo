//! Todos: detail, handoff bar, agent picker and the sidebar quick capture.
use super::*;

/// Todo editing: the open form, the sidebar quick capture and the Agent choice.
#[derive(Default)]
pub(super) struct TaskUi {
    pub(super) chosen_agent: Option<Agent>,
    /// The task whose 开始 is waiting for an Agent choice; true when it is "再开一个会话".
    pub(super) picking: Option<(String, bool)>,
    /// What 到期自动开工 would start, being picked in a todo's detail.
    pub(super) due_start: super::task_detail::DuePick,
    /// 交给另一个 Agent: what it would be told, open in the drawer.
    pub(super) pass_on: Option<super::pass_on::Passing>,
    pub(super) last_agent: Option<Agent>,
    /// 「在新 worktree 里」: new work gets its own worktree; off until turned on, then
    /// kept for the next start (#600).
    pub(super) in_worktree: bool,
    pub(super) form: Option<Form>,
    /// One-line capture in the sidebar; the full form is its "展开".
    pub(super) quick_task: Option<(Entity<Field>, gpui::Subscription)>,
    pub(super) quick_save: Option<task_save::Save>,
    /// A changed title after a successful save still edits that same task.
    pub(super) quick_original: Option<Task>,
    /// The card open in the board's 待办 column, and what it held when it last closed.
    pub(super) board_quick: Option<super::board::BoardQuick>,
    /// The space a closed card's words were for.
    pub(super) board_draft_space: Option<String>,
    pub(super) board_draft: String,
    /// The board closes immediately to allow a second independent capture.
    pub(super) board_saves: Vec<task_save::BoardSave>,
    pub(super) board_reopened: Option<RequestId>,
    pub(super) board_original: Option<Task>,
    /// The sidebar's todo list starts folded; sessions come first.
    pub(super) todos_open: bool,
    /// The folded part of the todo list (搁着 and closed) is shown.
    pub(super) todos_folded_open: bool,
    /// Agent commands the login shell finds; None until asked, or when it cannot tell.
    pub(super) found: Option<HashSet<String>>,
    pub(super) probing: bool,
    /// Criteria whose older evidence is unfolded in the todo detail.
    pub(super) expanded: HashSet<String>,
    /// The criterion whose 「挂一条证据」 list is open.
    pub(super) attaching: Option<String>,
}

impl TaskUi {
    pub(super) fn discard_quick_save(&mut self) {
        self.quick_save = None;
        self.quick_original = None;
    }
    /// A late answer belongs to the old registry. End that probe and ask again.
    pub(super) fn probe_answered(
        &mut self,
        asked: u64,
        now: u64,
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
            .or_else(|| self.workspace.agent_starts.get(&terminal).map(|s| s.agent))
            .unwrap_or(task.agent);
        let message = match state {
            HandoffState::Waiting => t!(
                "为待办「{title}」启动 {agent}，就绪后发送待办内容",
                title = &task.title,
                agent = self.host.agent_name(agent)
            ),
            HandoffState::Placed => t!("已放入待办内容，检查后在 Agent 里按回车发送").to_owned(),
            HandoffState::Sending => t!("正在发送待办内容").to_owned(),
            HandoffState::NotReady => t!("Agent 还没准备好，内容没有发送").to_owned(),
            HandoffState::Missing => t!(
                "找不到 {agent} 命令，内容没有发送。先安装它或把它加进 PATH，再点「再试一次」",
                agent = self.host.agent_name(agent)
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
        let first = self.first_agent();
        let mut order = self.host.agents();
        if let Some(index) = order.iter().position(|a| *a == first) {
            order[..=index].rotate_right(1);
        }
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
                    gpui::SharedString::from(format!(
                        "pick-{}-{task}",
                        self.host.agent_executable(agent)
                    )),
                    self.host.agent_name(agent),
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
        self.cancel_pending_notice(cx);
        if self.nav.overview() {
            self.overview.closed_only = false;
            self.overview.show_closed = false;
            self.overview.show_hidden = false;
            // A todo is written in the board's first column.
            self.show_overview(cx);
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
        let Some((field, _)) = &self.tasks.quick_task else {
            return;
        };
        let title = field.read(cx).text.trim().to_owned();
        if let Some(save) = &self.tasks.quick_save
            && save.reuse(save.task().is_some_and(|task| task.title == title))
        {
            let id = save.id.clone();
            self.retry_save(&id, cx);
            return;
        }
        if title.is_empty() {
            self.error = Some(t!("先写要做什么").into());
            cx.notify();
            return;
        }
        let original = self.tasks.quick_original.as_ref();
        let draft = if let Some(task) = original {
            Task {
                title,
                ..task.clone()
            }
        } else {
            Task {
                id: String::new(),
                space: self.nav.space.clone(),
                title,
                description: String::new(),
                acceptance: vec![],
                agent: self.workspace.settings.default_agent,
            }
        };
        let edit = task_save::Save::task_edit(draft, original);
        self.tasks.quick_save = Some(self.submit_save(edit, start, cx));
    }

    pub(super) fn expand_quick_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let save = self.tasks.quick_save.take();
        let original = self.tasks.quick_original.take();
        let title = self
            .tasks
            .quick_task
            .take()
            .map(|(f, _)| f.read(cx).text.clone())
            .unwrap_or_default();
        self.show_form(FormKind::Task, window, cx);
        if let Some(form) = &mut self.tasks.form {
            if let Some(task) = save
                .as_ref()
                .and_then(task_save::Save::task)
                .or(original.as_ref())
            {
                form.space.clone_from(&task.space);
                form.agent = task.agent;
            }
            form.sending = save;
            form.original = original;
            let field = &form.fields[0];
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
