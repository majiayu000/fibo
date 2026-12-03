//! Explicit connections between existing conversations in 逐个验收.
use super::*;
use super::{overview::quiet, review_output::review_target};

impl Workbench {
    pub(super) fn review_branch_section(
        &self,
        session: &AgentSession,
        cx: &Context<Self>,
    ) -> Option<gpui::Div> {
        let links = &self.workspace.review_branches;
        let mut children = links
            .iter()
            .filter(|(_, parent)| *parent == &session.id)
            .peekable();
        let parent = links.get(&session.id);
        if children.peek().is_none() && parent.is_none() {
            return None;
        }
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(T::S8))
            .border_t(px(T::BORDER_WIDTH))
            .border_color(T::color(T::border()))
            .pt(px(T::S12));
        if let Some(parent) = parent {
            let title = self
                .workspace
                .agent_sessions
                .iter()
                .find(|s| &s.id == parent)
                .map(|s| self.session_title(s))
                .unwrap_or_else(|| t!("会话不在当前列表").into());
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(T::S8))
                    .child(
                        label(t!("父会话 · {title}", title))
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(self.review_branch_unlink(
                        "unlink-review-parent".into(),
                        parent,
                        &session.id,
                        cx,
                    )),
            );
        }
        if children.peek().is_some() {
            section = section.child(label(t!("支线回报")));
        }
        for (child, _) in children {
            let branch = self
                .workspace
                .agent_sessions
                .iter()
                .find(|s| &s.id == child);
            let title = branch
                .map(|s| self.session_title(s))
                .unwrap_or_else(|| t!("会话不在当前列表").into());
            let mut row = div()
                .flex()
                .items_center()
                .gap(px(T::S8))
                .child(div().flex_1().min_w_0().truncate().child(title));
            if let Some(branch) = branch {
                let state = match branch.outcome {
                    Outcome::Abandoned => t!("已放弃"),
                    _ => status_of(&self.workspace, branch).label(),
                };
                let id = child.clone();
                let open = quiet(button(
                    format!("open-review-branch-{child}"),
                    t!("打开支线"),
                ))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(s) = this
                        .workspace
                        .agent_sessions
                        .iter()
                        .find(|s| s.id == id)
                        .cloned()
                    {
                        this.enter_card(&s, window, cx);
                    }
                }));
                row = row
                    .child(label(state))
                    .child(review_target("branch", 1, cx, open));
            }
            let unlink = self.review_branch_unlink(
                format!("unlink-review-branch-{child}").into(),
                &session.id,
                child,
                cx,
            );
            section = section.child(row.child(review_target("branch", 2, cx, unlink)));

            if branch.is_some() {
                let reply = self
                    .workspace
                    .content
                    .get(child)
                    .map(|c| c.last_reply.trim())
                    .filter(|reply| !reply.is_empty());
                let text = match reply {
                    Some(reply) => t!(
                        "最近回复 · {reply}",
                        reply = fibo_core::content::short(reply, 360)
                    ),
                    None => t!("尚无支线回复").to_owned(),
                };
                section = section.child(label(text).whitespace_normal());
            }
        }
        Some(section)
    }

    fn review_branch_unlink(
        &self,
        id: gpui::ElementId,
        parent: &str,
        child: &str,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let edit = Edit::ReviewBranch {
            parent: parent.to_owned(),
            child: child.to_owned(),
            attach: false,
        };
        quiet(button(id, t!("解除关联")))
            .on_click(cx.listener(move |this, _, _, cx| this.edit(edit.clone(), cx)))
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub fn visual_branch_tab(&self, cli_id: &str) -> bool {
        self.workspace
            .agent_sessions
            .iter()
            .find(|s| s.cli_session_id == cli_id)
            .and_then(|s| live_terminal(&self.workspace, s))
            .and_then(|t| self.workspace.terminal_tab(&t.id))
            .is_some_and(|tab| self.nav.tab.as_ref() == Some(&tab.id))
    }

    pub fn visual_review_branches(&self) -> Vec<(String, Outcome, String)> {
        let Some(parent) = self.overview.cleanup.get(self.overview.cleanup_index) else {
            return Vec::new();
        };
        self.workspace
            .review_branches
            .iter()
            .filter(|(_, id)| *id == parent)
            .filter_map(|(id, _)| {
                let s = self.workspace.agent_sessions.iter().find(|s| &s.id == id)?;
                let reply = self
                    .workspace
                    .content
                    .get(id)
                    .map(|c| c.last_reply.clone())
                    .unwrap_or_default();
                Some((s.cli_session_id.clone(), s.outcome.clone(), reply))
            })
            .collect()
    }
}
