//! 标记完成 from the keyboard, the menu bar or ⌘P: the focused pane's, under the same rule
//! as its header button. Marking done closes the terminal, so it only acts on a pane that
//! is in front, and says why when it does not.
use super::close_key::{CloseTarget, close_target};
use super::*;

impl Workbench {
    pub(in crate::workbench) fn complete_key(&mut self, cx: &mut Context<Self>) {
        match close_target(&self.over(cx)) {
            CloseTarget::Hosted => {
                if let Some(view) = self.hosted_view() {
                    view.update(cx, |shown, cx| shown.complete_key(cx));
                }
            }
            CloseTarget::Pane => self.complete_focused(cx),
            _ => self.refuse_complete(t!("先回到会话的终端，再标记完成"), cx),
        }
    }
    fn complete_focused(&mut self, cx: &mut Context<Self>) {
        let Some(terminal) =
            (self.nav.focused.clone()).filter(|id| self.layout.panes.contains_key(id))
        else {
            return self.refuse_complete(t!("先回到会话的终端，再标记完成"), cx);
        };
        // Pressed again while the first run plays.
        if self.completing(&terminal).is_some() {
            return;
        }
        if self.unbound_agent(&terminal) {
            return self.complete_unbound(terminal, cx);
        }
        let status = self.pane_status(&terminal).map(|(g, _)| g);
        let shown = (self.pane_session(&terminal))
            .filter(|s| s.outcome == Outcome::Open)
            .map(|s| ShownSession::capture(&self.workspace, s));
        match (shown, status) {
            (Some(shown), Some(g)) if g.offers_complete() => {
                self.complete_pane(terminal, &shown, cx);
            }
            (Some(_), Some(g)) => self.refuse_complete(
                t!("这个会话{state}，现在不能标记完成", state = g.label()),
                cx,
            ),
            _ => self.refuse_complete(t!("这个终端里没有可以标记完成的会话"), cx),
        }
    }
    fn refuse_complete(&mut self, why: impl Into<String>, cx: &mut Context<Self>) {
        self.show_toast(why.into(), None, true, cx);
    }
}

#[cfg(all(test, feature = "visual-test"))]
mod tests;
