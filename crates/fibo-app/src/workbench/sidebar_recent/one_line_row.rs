use super::*;
use crate::ui::theme::Flat as F;
use crate::workbench::render::session_keys::session_control;
use crate::workbench::sidebar_flat::ONE_LINE_ROW;

/// What a row keeps while it is scrolled out of the list.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum OutOfSight {
    /// Its place alone. Tab passes it by, as it has passed history since rows took focus.
    Place,
    /// Its place, name, focus and click: Tab and Return still reach what needs you.
    Keys,
}

impl Workbench {
    /// A one-line row with no second line, built when it comes into sight.
    pub(super) fn one_line_row(
        &self,
        listed: Listed,
        current: Option<&str>,
        out_of_sight: OutOfSight,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let (session, status, attention) = listed;
        let id = session.id.as_str();
        // Keep the selected row and rows that can change height in the ordinary layout.
        if current == Some(id)
            || self.sidebar.motion.moving()
            || self.marking(id)
            || self.peek_home(id)
            || self.layout.done_open.as_deref() == Some(id)
            || self
                .layout
                .renaming_session
                .as_ref()
                .is_some_and(|(s, ..)| s == id)
            || self
                .workspace
                .content
                .get(id)
                .is_some_and(|c| !c.subagents.is_empty())
        {
            return self.session_row(listed, current, None, End::State, cx);
        }
        #[cfg(feature = "visual-test")]
        if crate::workbench::visual::full_history() {
            return self.session_row(listed, current, None, End::State, cx);
        }

        let workbench = cx.entity().downgrade();
        let session = session.clone();
        let name = (out_of_sight == OutOfSight::Keys).then(|| self.session_title(&session));
        // Reserve the row's exact place in the scroll layout. Prepaint knows this frame's
        // position and clip, including a jump or a change in the rows above it.
        gpui::canvas(
            move |bounds, window, cx| {
                if !bounds.intersects(&window.content_mask().bounds) {
                    #[cfg(feature = "visual-test")]
                    crate::workbench::visual::skipped_row(name.is_some());
                    let mut row = keys_only(&workbench, session, name.as_deref()?, status);
                    row.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
                    return Some(row);
                }
                let mut row = workbench
                    .update(cx, |w, cx| {
                        w.flat_row(
                            w,
                            None,
                            (&session, status, attention),
                            None,
                            None,
                            End::State,
                            cx,
                        )
                        .mx(px(0.))
                        .w_full()
                        .into_any_element()
                    })
                    .ok()?;
                row.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
                Some(row)
            },
            |_, row, window, cx| {
                if let Some(mut row) = row {
                    row.paint(window, cx);
                }
            },
        )
        .mx(px(F::ROW_EDGE))
        .h(px(ONE_LINE_ROW))
        .flex_shrink_0()
        .into_any_element()
    }
}

/// The row under the id it has in sight, so focus stays on it as it scrolls in and out.
fn keys_only(
    workbench: &gpui::WeakEntity<Workbench>,
    session: AgentSession,
    name: &str,
    status: Status,
) -> gpui::AnyElement {
    let workbench = workbench.clone();
    let id = gpui::SharedString::from(format!("session-{}", session.id));
    session_control(div().id(id).size_full(), name, status)
        .on_click(move |_, window, cx| {
            let _ = workbench.update(cx, |w, cx| w.click_row(None, &session, None, window, cx));
        })
        .into_any_element()
}
