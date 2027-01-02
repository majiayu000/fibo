//! A field for a message: it grows with what is written until its owner's limit, then
//! scrolls; Enter sends and Shift-Enter breaks the line. It draws no box of its own, and its
//! colors can be given, for a card that looks the same on every theme.
use super::*;

/// What a composer adds to a field.
pub(super) struct Composer {
    /// The tallest it gets.
    most: Pixels,
    ink: Option<gpui::Hsla>,
    scroll: gpui::ScrollHandle,
    /// The caret that was last brought into sight, and in a text of what length: scrolling
    /// away from it afterwards is the user's.
    followed: Option<(usize, usize)>,
}

impl Field {
    /// Enter reports `Submit`, Esc `Cancel`.
    pub fn composer(mut self, most: f32) -> Self {
        self.composer = Some(Composer {
            most: px(most),
            ink: None,
            scroll: gpui::ScrollHandle::new(),
            followed: None,
        });
        self
    }
    pub fn ink(mut self, ink: gpui::Hsla) -> Self {
        if let Some(c) = &mut self.composer {
            c.ink = Some(ink);
        }
        self
    }
    pub(super) fn ink_color(&self) -> gpui::Hsla {
        (self.composer.as_ref().and_then(|c| c.ink)).unwrap_or(T::color(T::primary()))
    }
    pub(super) fn selection_color(&self) -> gpui::Hsla {
        match self.composer.as_ref().and_then(|c| c.ink) {
            Some(ink) => ink.opacity(0.2),
            None => T::color(T::selection()),
        }
    }
    /// The caret one drawn line up or down; at the first or last one, to its end.
    pub(super) fn step_line(&mut self, down: bool, extend: bool) {
        let head = self.head();
        let to = (self.drawn.as_ref())
            .and_then(|layout| {
                let at = layout.position_for_index(head)?;
                let line = layout.line_height();
                let y = match down {
                    true => at.y + line * 1.5,
                    false => at.y - line * 0.5,
                };
                let bounds = layout.bounds();
                (y > bounds.top() && y < bounds.bottom())
                    .then(|| self.index_at(gpui::point(at.x, y)))
            })
            .unwrap_or(if down { self.text.len() } else { 0 });
        self.move_to(to, extend);
    }

    pub(super) fn composer_view(
        &self,
        text: gpui::StyledText,
        caret: Option<usize>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(c) = &self.composer else {
            return div().into_any_element();
        };
        let (entity, layout, scroll) = (cx.entity(), text.layout().clone(), c.scroll.clone());
        let ink = self.ink_color();
        let frame = div()
            .id("field")
            .role(gpui::accesskit::Role::MultilineTextInput)
            .aria_label(self.label.clone())
            .w_full()
            .max_h(c.most)
            .overflow_y_scroll()
            .track_scroll(&c.scroll)
            .cursor_text()
            .text_color(if self.text.is_empty() {
                match c.ink {
                    Some(ink) => ink.opacity(0.76),
                    None => T::color(T::muted()),
                }
            } else {
                ink
            });
        self.wired(frame, cx)
            .child(
                div().relative().child(text).child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, cx| {
                            if let Some(at) = caret.and_then(|i| layout.position_for_index(i)) {
                                window.paint_quad(gpui::fill(
                                    Bounds::new(
                                        at,
                                        gpui::size(px(T::CARET_WIDTH), layout.line_height()),
                                    ),
                                    ink,
                                ));
                                let line =
                                    Bounds::new(at, gpui::size(px(1.), layout.line_height()));
                                let moved =
                                    entity.update(cx, |f, _| f.bring_into_sight(line, &scroll));
                                if moved {
                                    let next = entity.clone();
                                    window.on_next_frame(move |_, cx| {
                                        next.update(cx, |_, cx| cx.notify());
                                    });
                                }
                            }
                            let focus = entity.read(cx).focus.clone();
                            window.handle_input(
                                &focus,
                                ElementInputHandler::new(bounds, entity.clone()),
                                cx,
                            );
                        },
                    )
                    .absolute()
                    .size_full(),
                ),
            )
            .into_any_element()
    }
    /// Scrolls to the caret after it moved; true when that changed what is in sight.
    fn bring_into_sight(&mut self, caret: Bounds<Pixels>, scroll: &gpui::ScrollHandle) -> bool {
        let now = (self.head(), self.text.len());
        let Some(c) = &mut self.composer else {
            return false;
        };
        if c.followed == Some(now) {
            return false;
        }
        c.followed = Some(now);
        let view = scroll.bounds();
        let below = (caret.bottom() - view.bottom()).max(px(0.));
        let above = (view.top() - caret.top()).max(px(0.));
        if below <= px(0.5) && above <= px(0.5) {
            return false;
        }
        let at = scroll.offset();
        scroll.set_offset(gpui::point(at.x, at.y - below + above));
        true
    }
}
