//! 额度恢复后接着做: the box on a card whose turn the usage limit ended, and the line under
//! it saying when it goes on, what holds it back, or what came of it. What may be ticked and
//! every word come from core (`model/scheduled.rs`); the host does the sending.
use super::hooks::tick_box;
use super::*;

impl Workbench {
    /// The box and its line. `brief`: a board card, which speaks only while there is
    /// something to tick; the drawer also says what came of it afterwards.
    pub(super) fn continue_row(
        &self,
        session: &str,
        brief: bool,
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
        let id = session.to_owned();
        Some(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .children(ticked.map(|on| {
                    let id = id.clone();
                    tick_box("continue-after-quota", on, t!("额度恢复后接着做").into()).on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.edit(
                                Edit::ContinueAfterQuota {
                                    session: id.clone(),
                                    turn: turn.clone(),
                                    on: !on,
                                },
                                cx,
                            );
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
}
