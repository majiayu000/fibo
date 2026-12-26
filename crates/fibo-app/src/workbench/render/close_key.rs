//! ⌘W, pressed or picked from 文件 → 关闭窗格: what lies over the panes closes first, as a
//! Mac app's ⌘W closes its sheet before the window; the focused terminal only when nothing
//! is over it.
use super::*;

/// What ⌘W closes now.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::workbench) enum CloseTarget {
    Worktree,
    Settings,
    Diagnostics,
    Search,
    /// The close question is open: ⌘W does not close a second thing behind it.
    Nothing,
    Menu,
    Peek,
    Hosted,
    Form,
    ReviewChanges,
    Overview,
    TaskDetail,
    Pane,
}

/// What is open over the panes.
#[derive(Default)]
pub(in crate::workbench) struct Over {
    pub worktree: bool,
    pub settings: bool,
    pub diagnostics: bool,
    pub search: bool,
    pub confirm: bool,
    pub menu: bool,
    pub peek: bool,
    pub hosted: bool,
    pub form: bool,
    pub review_changes: bool,
    pub overview: bool,
    pub task_detail: bool,
}

/// The topmost open thing, in the reverse of the order the window draws them
/// (`window_layers`, then the peek over the main area, then the page in it).
pub(in crate::workbench) fn close_target(over: &Over) -> CloseTarget {
    [
        (over.worktree, CloseTarget::Worktree),
        (over.settings, CloseTarget::Settings),
        (over.diagnostics, CloseTarget::Diagnostics),
        (over.search, CloseTarget::Search),
        (over.confirm, CloseTarget::Nothing),
        (over.menu, CloseTarget::Menu),
        (over.peek, CloseTarget::Peek),
        (over.hosted, CloseTarget::Hosted),
        (over.form, CloseTarget::Form),
        (over.review_changes, CloseTarget::ReviewChanges),
        (over.overview, CloseTarget::Overview),
        (over.task_detail, CloseTarget::TaskDetail),
    ]
    .into_iter()
    .find_map(|(open, target)| open.then_some(target))
    .unwrap_or(CloseTarget::Pane)
}

impl Workbench {
    pub(super) fn over(&self, cx: &gpui::App) -> Over {
        Over {
            worktree: self.layout.worktree_form.is_some(),
            settings: self.settings.is_some(),
            diagnostics: self.diagnostics.is_some(),
            search: self.search.is_open(),
            confirm: self.layout.confirm_close.is_some() || self.ci_fix_open(cx),
            menu: self.menu_open(),
            peek: self.peek.is_some(),
            hosted: self.hosts.showing.is_some(),
            form: self.tasks.form.is_some(),
            review_changes: self.review_changes_view().is_some(),
            overview: self.overview_active(),
            task_detail: self.open_task_detail().is_some(),
        }
    }
    /// The keymap's 关闭 (Action::Close), from the key or the menu bar.
    pub(in crate::workbench) fn close_key(&mut self, cx: &mut Context<Self>) {
        match close_target(&self.over(cx)) {
            CloseTarget::Worktree => return self.dismiss_worktree(cx),
            CloseTarget::Settings => return self.close_settings(cx),
            CloseTarget::Diagnostics => self.hide_diagnostics(cx),
            CloseTarget::Search => self.close_search(cx),
            CloseTarget::Nothing => {}
            CloseTarget::Menu => self.dismiss_top_layer(cx),
            CloseTarget::Peek => self.dismiss_peek(cx),
            CloseTarget::Hosted => {
                if let Some(view) = self.hosted_view() {
                    view.update(cx, |shown, cx| shown.close_key(cx));
                }
            }
            CloseTarget::Form => {
                self.close_form(cx);
                self.nav.pending_focus = true;
            }
            CloseTarget::ReviewChanges => self.close_review_changes(cx),
            // The pending pane covers the current tab or board. Never close its source.
            CloseTarget::Pane | CloseTarget::TaskDetail | CloseTarget::Overview
                if self.opening_here().is_some() =>
            {
                self.layout.opening = None;
                self.nav.pending_focus = true;
            }
            CloseTarget::Overview => self.leave_overview(cx),
            CloseTarget::TaskDetail => {
                self.nav.task_detail = None;
                self.nav.pending_focus = true;
            }
            CloseTarget::Pane => self.close_focused(cx),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{CloseTarget, Over, close_target};

    #[test]
    fn cmd_w_closes_what_is_over_the_panes_before_the_terminal() {
        assert_eq!(close_target(&Over::default()), CloseTarget::Pane);
        let only = |set: fn(&mut Over)| {
            let mut over = Over::default();
            set(&mut over);
            close_target(&over)
        };
        assert_eq!(only(|o| o.search = true), CloseTarget::Search);
        assert_eq!(only(|o| o.form = true), CloseTarget::Form);
        assert_eq!(only(|o| o.overview = true), CloseTarget::Overview);
        let changes_over_review = Over {
            review_changes: true,
            overview: true,
            ..Over::default()
        };
        assert_eq!(
            close_target(&changes_over_review),
            CloseTarget::ReviewChanges
        );
        assert_eq!(only(|o| o.task_detail = true), CloseTarget::TaskDetail);
        assert_eq!(only(|o| o.settings = true), CloseTarget::Settings);
        assert_eq!(only(|o| o.diagnostics = true), CloseTarget::Diagnostics);
        assert_eq!(only(|o| o.menu = true), CloseTarget::Menu);
        assert_eq!(only(|o| o.peek = true), CloseTarget::Peek);
        assert_eq!(only(|o| o.confirm = true), CloseTarget::Nothing);
        // Topmost first, whatever else is open beneath.
        let mut all = Over {
            worktree: true,
            settings: true,
            diagnostics: true,
            search: true,
            confirm: true,
            menu: true,
            peek: true,
            hosted: true,
            form: true,
            review_changes: true,
            overview: true,
            task_detail: true,
        };
        assert_eq!(close_target(&all), CloseTarget::Worktree);
        all.worktree = false;
        assert_eq!(close_target(&all), CloseTarget::Settings);
        let mut hosted = Over {
            overview: true,
            hosted: true,
            ..Over::default()
        };
        assert_eq!(close_target(&hosted), CloseTarget::Hosted);
        hosted.peek = true;
        assert_eq!(close_target(&hosted), CloseTarget::Peek);
        let palette_over_board = Over {
            search: true,
            overview: true,
            ..Over::default()
        };
        assert_eq!(close_target(&palette_over_board), CloseTarget::Search);
        let form_over_board = Over {
            form: true,
            overview: true,
            ..Over::default()
        };
        assert_eq!(close_target(&form_over_board), CloseTarget::Form);
        let board_over_detail = Over {
            overview: true,
            task_detail: true,
            ..Over::default()
        };
        assert_eq!(close_target(&board_over_detail), CloseTarget::Overview);
    }
}
