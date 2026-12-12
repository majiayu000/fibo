//! 设置's controls shared by its pages: cards, segments, switches and key caps.
use super::*;

/// An outlined button: plain enough for a row, still plainly a button.
pub(super) fn secondary(
    id: impl Into<gpui::ElementId>,
    text: impl Into<gpui::SharedString>,
) -> gpui::Stateful<gpui::Div> {
    button(id, text)
        .flex_shrink_0()
        .h(px(SEGMENT_HEIGHT))
        .px(px(T::S10))
        .border(px(T::BORDER_WIDTH))
        .border_color(T::color(T::control()))
        .bg(T::color(T::popover()))
        .text_color(T::color(T::primary()))
}
/// A card: rows separated by hairlines, as macOS groups its settings.
pub(super) fn card() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(T::CARD_RADIUS))
        .border(px(T::BORDER_WIDTH))
        .border_color(T::color(T::card_border()))
        .bg(T::color(T::popover()))
        .overflow_hidden()
}
pub(super) fn heading(text: &'static str) -> gpui::Div {
    div()
        .pt(px(T::S20))
        .pb(px(T::S8))
        .px(px(T::S4))
        .text_size(px(T::META))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(T::color(T::secondary()))
        .child(text)
}
/// One segment of a segmented control.
pub(super) fn segment(
    id: impl Into<gpui::ElementId>,
    text: impl Into<gpui::SharedString>,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    let text = text.into();
    div()
        .id(id)
        .role(gpui::accesskit::Role::Button)
        .aria_label(text.clone())
        .h(px(SEGMENT_HEIGHT - T::S4))
        .px(px(T::S10))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(T::CONTROL_RADIUS - T::S2))
        .text_size(px(T::SMALL))
        .cursor_pointer()
        .border(px(T::BORDER_WIDTH))
        .map(|d| {
            if on {
                d.bg(T::color(T::popover()))
                    .border_color(T::color(T::control()))
                    .text_color(T::color(T::primary()))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .shadow_sm()
            } else {
                d.border_color(gpui::transparent_black())
                    .text_color(T::color(T::secondary()))
                    .hover(|s| s.text_color(T::color(T::primary())))
            }
        })
        .child(text)
}
pub(super) fn segments() -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(T::S2))
        .p(px(T::S2))
        .rounded(px(T::CONTROL_RADIUS))
        .bg(T::color(T::chip()))
        .border(px(T::BORDER_WIDTH))
        .border_color(T::color(T::border()))
}
/// An on/off switch; the knob sits on the side it means.
pub(in crate::workbench) fn switch(
    id: impl Into<gpui::ElementId>,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    switch_label(switch_body(on).id(id), on)
}

fn switch_label(view: gpui::Stateful<gpui::Div>, on: bool) -> gpui::Stateful<gpui::Div> {
    view.role(gpui::accesskit::Role::Switch).aria_label(if on {
        t!("已开启")
    } else {
        t!("已关闭")
    })
}

fn switch_body(on: bool) -> gpui::Div {
    div()
        .w(px(SWITCH_WIDTH))
        .h(px(SWITCH_HEIGHT))
        .flex_shrink_0()
        .p(px(T::S2))
        .flex()
        .items_center()
        .when(on, |d| d.justify_end())
        .rounded_full()
        .cursor_pointer()
        .bg(T::color(if on { T::accent() } else { T::control() }))
        .child(
            div()
                .size(px(SWITCH_HEIGHT - T::S4))
                .rounded_full()
                .bg(T::color(if on { T::on_accent() } else { T::popover() }))
                .shadow_sm(),
        )
}
impl SettingsView {
    pub(super) fn control_handle(&self, id: gpui::ElementId, cx: &gpui::App) -> gpui::FocusHandle {
        self.control_focus
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// When a plugin opens a different page the old click target disappears.
    /// Give the new page a real focus target before the next key arrives.
    pub(super) fn focus_control(
        &self,
        id: impl Into<gpui::ElementId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = self.control_handle(id.into(), cx);
        window.focus(&focus, cx);
        *self.reveal_control.borrow_mut() = Some(focus);
        cx.notify();
    }

    pub(super) fn keyboard_button(
        &self,
        view: gpui::Stateful<gpui::Div>,
        cx: &gpui::App,
    ) -> gpui::Stateful<gpui::Div> {
        self.keyboard_control(view, cx).focus_visible(focus_ring)
    }

    fn keyboard_control(
        &self,
        view: gpui::Stateful<gpui::Div>,
        cx: &gpui::App,
    ) -> gpui::Stateful<gpui::Div> {
        let id = gpui::Element::id(&view).expect("settings control id");
        let focus = self.control_handle(id, cx);
        let view = view.track_focus(&focus);
        if self.reveal_control.borrow().as_ref() != Some(&focus) {
            return view;
        }
        self.reveal_control.take();
        // Only the newly focused control needs measuring. A button or an entire
        // plugin row can be the target, even when it starts outside the viewport.
        let scroll = self.market.scroll.clone();
        view.relative().child(
            gpui::canvas(
                move |bounds, window, _| {
                    let viewport = scroll.bounds();
                    let inset = px(T::S4);
                    let delta = if bounds.top() - inset < viewport.top() {
                        viewport.top() - bounds.top() + inset
                    } else if bounds.bottom() + inset > viewport.bottom() {
                        viewport.bottom() - bounds.bottom() - inset
                    } else {
                        return;
                    };
                    let mut offset = scroll.offset();
                    offset.y += delta;
                    scroll.set_offset(offset);
                    window.on_next_frame(|window, _| window.refresh());
                },
                |_, _, _, _| (),
            )
            .absolute()
            .inset_0(),
        )
    }

    pub(super) fn switch(
        &self,
        id: impl Into<gpui::ElementId>,
        on: bool,
        cx: &gpui::App,
    ) -> gpui::Stateful<gpui::Div> {
        let id = id.into();
        #[cfg(feature = "visual-test")]
        if let Some(states) = &self.keyboard_switches {
            states.borrow_mut().insert(id.to_string(), on);
        }
        self.keyboard_control(switch(id, on), cx)
            .focus_visible(|style| {
                // Leave a gap even when the active track and the ring share a tone.
                let outline = |color, spread| gpui::BoxShadow {
                    color: T::color(color),
                    offset: gpui::point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(spread),
                    inset: false,
                };
                style.shadow(vec![
                    outline(T::link(), T::S4),
                    outline(T::popover(), T::S2),
                ])
            })
    }
}

/// A chord drawn as a key cap.
pub(super) fn keycap(text: impl Into<gpui::SharedString>, muted: bool) -> gpui::Div {
    div()
        .h(px(SEGMENT_HEIGHT - T::S2))
        .px(px(T::S8))
        .flex()
        .items_center()
        .rounded(px(T::CHIP_RADIUS + T::S2))
        .border(px(T::BORDER_WIDTH))
        .border_b(px(T::BORDER_WIDTH * 2.))
        .border_color(T::color(T::control()))
        .bg(T::color(T::popover()))
        .text_size(px(T::SMALL))
        .text_color(T::color(if muted { T::muted() } else { T::primary() }))
        .child(text.into())
}
