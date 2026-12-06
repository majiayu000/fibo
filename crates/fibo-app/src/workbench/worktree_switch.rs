//! 「在新 worktree 里」 where new work starts: the empty tab and a to-do's Agent picker
//! (#600, docs/worktree-sessions/spec.md). The host makes the worktree (`NewWorktree`);
//! here is only whether to ask.
use super::*;
use crate::workbench::render::TextTip;

impl Workbench {
    /// The space's folder is in a git repository, as this machine reads it. Another
    /// machine's folders aren't here to read, so the switch isn't offered for them yet.
    fn worktree_possible(&self, space: &str, cx: &Context<Self>) -> bool {
        let dir = self.workspace.space_start_dir(space);
        !self.host.attached() && self.git_branch(dir, cx).is_some()
    }

    fn worktree_wanted(&self, space: &str, cx: &Context<Self>) -> bool {
        self.tasks.in_worktree && self.worktree_possible(space, cx)
    }

    pub(super) fn worktree_wanted_for_task(&self, task: &str, cx: &Context<Self>) -> bool {
        (self.workspace.tasks.iter().find(|t| t.id == task))
            .is_some_and(|t| self.worktree_wanted(&t.space, cx))
    }

    /// The empty tab's Agent buttons and 「空终端」.
    pub(super) fn start_from_empty_tab(&mut self, agent: Option<Agent>, cx: &mut Context<Self>) {
        let worktree = self.worktree_wanted(&self.nav.space.clone(), cx);
        if let Some(agent) = agent {
            self.tasks.last_agent = Some(agent);
            self.tasks.chosen_agent = Some(agent);
        }
        self.launch_in_slot(
            Launch {
                worktree,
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
        self.worktree_possible(space, cx)
            .then(|| self.worktree_switch_row(format!("worktree-{space}"), cx))
    }

    pub(super) fn worktree_switch_for_task(
        &self,
        task: &str,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let space = &self.workspace.tasks.iter().find(|t| t.id == task)?.space;
        self.worktree_possible(space, cx)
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
                        t!("新分支 fibo/…，从当前 HEAD 开，放在仓库旁边的 <仓库名>-worktrees 里")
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
impl Workbench {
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
