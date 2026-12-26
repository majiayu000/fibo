//! 「在新 worktree 里」 on the tab strip, in ⌘P, the empty tab and a to-do's Agent picker
//! (#600, docs/worktree-sessions/spec.md). The host makes the worktree (`NewWorktree`);
//! here is only whether to ask.
use super::*;
use crate::workbench::render::TextTip;

impl Workbench {
    /// The space's folder is in a git repository, as its own host reads it.
    pub(super) fn worktree_possible(&self, space: &str, cx: &Context<Self>) -> bool {
        let dir = self.workspace.space_start_dir(space);
        self.git_branch(dir, cx).is_some()
    }

    /// Option-＋ creates directly, without changing the Agent picker's remembered switch.
    pub(super) fn open_worktree_tab(&mut self, cx: &mut Context<Self>) {
        // Option-＋ can arrive before branch discovery. The host doing the
        // creation decides whether the folder is a repository.
        if self.workspace.space_start_dir(&self.nav.space).is_empty() {
            self.error = Some(t!("当前目录不是 Git 工作树").into());
            cx.notify();
            return;
        }
        self.launch_in_slot(
            Launch {
                worktree: Some(Default::default()),
                ..Launch::default()
            },
            cx,
        );
    }

    pub(super) fn worktree_tab_button(&self, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        let title = t!("在新 worktree 里新建终端");
        let tip = if cx.global::<worktree_form::AutoName>().0 {
            t!("自动命名并创建工作树，按住 Shift 点击可修改")
        } else {
            title
        };
        let button = icon_button("new-worktree", "icons/worktree.svg", title)
            .tooltip(move |_, cx| cx.new(|_| TextTip(tip.into())).into())
            .on_click(cx.listener(|this, event: &gpui::ClickEvent, window, cx| {
                this.new_worktree(event.modifiers().shift, window, cx)
            }));
        #[cfg(feature = "visual-test")]
        let button = button.relative().child(
            gpui::canvas(
                |_, _, _| (),
                |bounds, _, _, _| TAB_BUTTON.set(Some(bounds.center())),
            )
            .absolute()
            .size_full(),
        );
        button
    }

    // While discovery is pending or unavailable, keep a checked switch visible
    // and let NewWorktree on the owning host create or refuse the worktree.
    fn show_worktree_switch(&self, space: &str, cx: &Context<Self>) -> bool {
        let dir = self.workspace.space_start_dir(space);
        self.branch_reply(dir, false, cx)
            .map_or(self.tasks.in_worktree, |branch| branch.name.is_some())
    }

    fn worktree_wanted(&self, space: &str, cx: &Context<Self>) -> bool {
        self.tasks.in_worktree && self.show_worktree_switch(space, cx)
    }

    pub(super) fn worktree_wanted_for_task(&self, task: &str, cx: &Context<Self>) -> bool {
        (self.workspace.tasks.iter().find(|t| t.id == task))
            .is_some_and(|t| self.worktree_wanted(&t.space, cx))
    }

    /// The empty tab's Agent buttons and 「空终端」.
    pub(super) fn start_from_empty_tab(&mut self, agent: Option<Agent>, cx: &mut Context<Self>) {
        let worktree = self.worktree_wanted(&self.nav.space, cx);
        if let Some(agent) = agent {
            self.tasks.last_agent = Some(agent);
            self.tasks.chosen_agent = Some(agent);
        }
        self.launch_in_slot(
            Launch {
                worktree: worktree.then(Default::default),
                ..Launch::default()
            },
            cx,
        );
        if agent.is_some() {
            self.read_hooks(cx);
        }
    }

    pub(super) fn worktree_switch(
        &self,
        space: &str,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        self.show_worktree_switch(space, cx)
            .then(|| self.worktree_switch_row(format!("worktree-{space}"), cx))
    }

    pub(super) fn worktree_switch_for_task(
        &self,
        task: &str,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let space = &self.workspace.tasks.iter().find(|t| t.id == task)?.space;
        self.show_worktree_switch(space, cx)
            .then(|| self.worktree_switch_row(format!("worktree-task-{task}"), cx))
    }

    fn worktree_switch_row(&self, id: String, cx: &Context<Self>) -> gpui::AnyElement {
        let on = self.tasks.in_worktree;
        div()
            .id(gpui::SharedString::from(id))
            .flex()
            .items_center()
            .gap(px(T::S6))
            .cursor_pointer()
            .text_size(px(T::META))
            .text_color(T::color(T::secondary()))
            .child(super::settings::on_off("worktree-switch", on))
            .child(t!("在新 worktree 里"))
            .tooltip(|_, cx| {
                cx.new(|_| {
                    TextTip(
                        t!("新分支 fibo/…，从当前 HEAD 开，放在仓库旁边的 <仓库名>.worktrees 里")
                            .into(),
                    )
                })
                .into()
            })
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.tasks.in_worktree = !this.tasks.in_worktree;
                cx.notify();
            }))
            .into_any_element()
    }
}

#[cfg(feature = "visual-test")]
thread_local! {
    static TAB_BUTTON: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>> = const { std::cell::Cell::new(None) };
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub fn visual_take_worktree_button() -> Option<gpui::Point<gpui::Pixels>> {
        TAB_BUTTON.take()
    }

    pub fn visual_worktree_terminals(&self) -> Vec<(String, String)> {
        self.workspace
            .terminals
            .iter()
            .filter(|t| t.space == self.nav.space)
            .map(|t| {
                (
                    self.workspace
                        .terminal_home(&t.id)
                        .unwrap_or_default()
                        .to_owned(),
                    self.workspace.terminal_cwd(t),
                )
            })
            .collect()
    }

    pub fn visual_worktree_offered(&self, cx: &Context<Self>) -> bool {
        self.worktree_possible(&self.nav.space, cx)
    }
    pub fn visual_close_first_run(&mut self, cx: &mut Context<Self>) {
        if self.first_run.on {
            self.finish_first_run(cx);
        }
    }
    /// The shown tab's first terminal's directory, once there is one, and the error line.
    pub fn visual_started_in(&self) -> (Option<String>, Option<String>) {
        let cwd = (self.nav.tab.as_ref())
            .and_then(|tab| self.workspace.tab_terminals(tab).first().cloned())
            .and_then(|id| self.workspace.terminals.iter().find(|t| t.id == id))
            .map(|t| t.cwd.clone());
        (cwd, self.error.clone())
    }
    pub fn visual_worktree_toggle(&mut self, cx: &mut Context<Self>) {
        self.tasks.in_worktree = !self.tasks.in_worktree;
        cx.notify();
    }
    pub fn visual_start_from_empty_tab(&mut self, cx: &mut Context<Self>) {
        self.start_from_empty_tab(None, cx);
    }
}
