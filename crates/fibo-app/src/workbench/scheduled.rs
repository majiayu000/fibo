//! 额度恢复后接着做: the box on a card whose turn the usage limit ended, and the line under
//! it saying when it goes on, what holds it back, or what came of it. What may be ticked and
//! every word come from core (`model/scheduled.rs`); the host does the sending.
use super::hooks::tick_box;
use super::*;

impl Workbench {
    /// The box and its line. `brief`: a board card, which speaks only while there is
    /// something to tick; the drawer also says what came of it afterwards. `self` owns the
    /// session; `host` is its machine when another window shows the card.
    pub(super) fn continue_row(
        &self,
        session: &str,
        brief: bool,
        host: Option<&str>,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let content = self.workspace.content.get(session)?;
        let shown = self.workspace.continue_shown(session, now())?;
        let (ticked, line) = (shown.ticked, shown.line);
        // Core offers it only for the turn the limit ended, so no box means that has passed.
        if brief && ticked.is_none() {
            return None;
        }
        let turn = content.turn_key.clone();
        let (id, host) = (session.to_owned(), host.map(str::to_owned));
        Some(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .children(ticked.map(|on| {
                    tick_box("continue-after-quota", on, t!("额度恢复后接着做").into()).on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.continue_after_quota(host.as_deref(), &id, &turn, !on, cx);
                        }),
                    )
                }))
                .children(line.map(|line| {
                    div()
                        .min_w_0()
                        .text_size(px(T::META))
                        .text_color(T::color(T::muted()))
                        .child(line)
                }))
                .id(gpui::SharedString::from(format!("continue-{session}")))
                .into_any_element(),
        )
    }
    /// Ticks or unticks it on the machine that owns the session.
    pub(super) fn continue_after_quota(
        &mut self,
        host: Option<&str>,
        session: &str,
        turn: &str,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        let (session, turn) = (session.to_owned(), turn.to_owned());
        self.on_sidebar_owner(host, cx, |owner, cx| {
            owner.edit(Edit::ContinueAfterQuota { session, turn, on }, cx)
        });
    }
}
