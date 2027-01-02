//! Board-local motion overlay (R8): the Needs column halo and Running cards' bottom comet
//! paint in a small sibling view above the cached board body so 20 Hz steps never mark
//! `Workbench`, `SidebarView`, `TabStripView`, or `BoardBodyView` dirty.
use super::*;
use gpui::{
    Bounds, ContentMask, Hsla, Pixels, TransformationMatrix, linear_color_stop, linear_gradient,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;

struct HaloMark {
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    hue: Hsla,
}
impl HaloMark {
    fn shown(&self) -> bool {
        !self.bounds.intersect(&self.mask.bounds).is_empty()
    }
}

struct SweepMark {
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    hue: Hsla,
}
impl SweepMark {
    fn shown(&self) -> bool {
        !self.bounds.intersect(&self.mask.bounds).is_empty()
    }
}

/// Geometry registered during `BoardBodyView` prepaint and painted by `BoardMotionView`.
#[derive(Default)]
pub(in crate::workbench) struct BoardMarks {
    halos: RefCell<Vec<HaloMark>>,
    sweeps: RefCell<Vec<SweepMark>>,
    live: Cell<bool>,
    /// True when the latest frame was woken solely by the 50 ms board motion timer.
    motion_tick: Cell<bool>,
}

impl BoardMarks {
    pub(in crate::workbench) fn clear(&self) {
        self.halos.borrow_mut().clear();
        self.sweeps.borrow_mut().clear();
        self.live.set(false);
    }

    pub(in crate::workbench) fn take_motion_tick(&self) -> bool {
        self.motion_tick.replace(false)
    }
}

/// Cached board columns and header (or 总管, in their place): rebuilds only on workbench
/// updates, window activation, or column list scrolling, never on 50 ms motion ticks.
pub(in crate::workbench) struct BoardBodyView {
    workbench: gpui::WeakEntity<Workbench>,
    marks: Rc<BoardMarks>,
    window_observer: bool,
    _watch: gpui::Subscription,
}

impl BoardBodyView {
    pub(in crate::workbench) fn new(
        workbench: &Entity<Workbench>,
        marks: Rc<BoardMarks>,
        cx: &mut Context<Workbench>,
    ) -> Entity<Self> {
        let weak = workbench.downgrade();
        cx.new(|cx| Self {
            workbench: weak,
            marks,
            window_observer: false,
            _watch: cx.observe(workbench, |_, _, cx| cx.notify()),
        })
    }
}

impl Render for BoardBodyView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "visual-test")]
        BOARD_BODY_DRAWS.fetch_add(1, Ordering::Relaxed);
        if !self.window_observer {
            self.window_observer = true;
            cx.observe_window_activation(window, |_, _, cx| cx.notify())
                .detach();
        }
        self.marks.clear();
        self.workbench
            .update(cx, |w, cx| w.board_body_content(window, cx))
            .map(IntoElement::into_any_element)
            .unwrap_or_else(|_| gpui::Empty.into_any_element())
    }
}

/// Overlay view that paints the Needs halo and Running card sweeps at 20 Hz without
/// notifying `Workbench` or re-laying out the board, sidebar, or tab strip.
pub(in crate::workbench) struct BoardMotionView {
    marks: Rc<BoardMarks>,
    window_observer: bool,
}

impl BoardMotionView {
    pub(in crate::workbench) fn new(
        marks: Rc<BoardMarks>,
        cx: &mut Context<Workbench>,
    ) -> Entity<Self> {
        cx.new(|_| Self {
            marks,
            window_observer: false,
        })
    }
}

fn schedule_motion(view: &Entity<BoardMotionView>, marks: &Rc<BoardMarks>, cx: &mut gpui::App) {
    if MOTION.swap(true, Ordering::Relaxed) {
        return;
    }
    let weak = view.downgrade();
    let marks = marks.clone();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(MOTION_STEP).await;
        MOTION.store(false, Ordering::Relaxed);
        marks.motion_tick.set(true);
        let _ = weak.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

impl Render for BoardMotionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.window_observer {
            self.window_observer = true;
            cx.observe_window_activation(window, |_, _, cx| cx.notify())
                .detach();
        }
        let active = crate::ui::window_active(window) && !fibo_core::effect::reduce_motion();
        let marks = self.marks.clone();
        let view = cx.entity();
        gpui::canvas(
            |_, _, _| (),
            move |_, (), window, cx| {
                let halos = marks.halos.borrow();
                let sweeps = marks.sweeps.borrow();
                let has_shown = active
                    && (halos.iter().any(HaloMark::shown) || sweeps.iter().any(SweepMark::shown));
                marks.live.set(has_shown);
                if !has_shown {
                    return;
                }
                #[cfg(feature = "visual-test")]
                BOARD_MOTION_DRAWS.fetch_add(1, Ordering::Relaxed);
                let scale = window.scale_factor();
                if !halos.is_empty() {
                    let t = crate::workbench::pace::phase(HALO);
                    let k = 0.7 + 0.8 * t;
                    for halo in halos.iter().filter(|h| h.shown()) {
                        let center = halo.bounds.center();
                        let scaled = TransformationMatrix::unit()
                            .translate(center.scale(scale))
                            .scale(gpui::size(k, k))
                            .translate(center.scale(-scale));
                        window.with_content_mask(Some(halo.mask), |window| {
                            window
                                .paint_svg(
                                    halo.bounds,
                                    "icons/ring.svg".into(),
                                    None,
                                    scaled,
                                    halo.hue.opacity(0.7 * (1. - t)),
                                    cx,
                                )
                                .ok();
                        });
                    }
                }
                if !sweeps.is_empty() {
                    let t = crate::workbench::pace::phase(SWEEP);
                    for sweep in sweeps.iter().filter(|s| s.shown()) {
                        let width = sweep.bounds.size.width * 0.4;
                        let left =
                            sweep.bounds.origin.x + sweep.bounds.size.width * (-0.4 + 1.4 * t);
                        let bar = Bounds::new(
                            gpui::point(left, sweep.bounds.origin.y),
                            gpui::size(width, sweep.bounds.size.height),
                        );
                        let clip = sweep.mask.intersect(&ContentMask {
                            bounds: sweep.bounds,
                        });
                        if !clip.bounds.is_empty() {
                            window.with_content_mask(Some(clip), |window| {
                                window.paint_quad(gpui::fill(
                                    bar,
                                    linear_gradient(
                                        90.,
                                        linear_color_stop(sweep.hue.opacity(0.), 0.),
                                        linear_color_stop(sweep.hue, 1.),
                                    ),
                                ));
                            });
                        }
                    }
                }
                schedule_motion(&view, &marks, cx);
            },
        )
        .absolute()
        .inset_0()
    }
}

impl Workbench {
    /// Registers a Needs column halo slot for `BoardMotionView`.
    pub(super) fn halo_probe(&self, hue: Hsla) -> Option<gpui::AnyElement> {
        let marks = self.board_marks()?;
        let note = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut gpui::App| {
            let mask = window.content_mask();
            marks
                .halos
                .borrow_mut()
                .push(HaloMark { bounds, mask, hue });
        };
        Some(
            gpui::canvas(note, |_, (), _, _| {})
                .absolute()
                .inset_0()
                .into_any_element(),
        )
    }

    /// Registers a Running card bottom sweep slot for `BoardMotionView`.
    pub(super) fn sweep_probe(&self, hue: Hsla) -> Option<gpui::AnyElement> {
        let marks = self.board_marks()?;
        let note = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut gpui::App| {
            let mask = window.content_mask();
            marks
                .sweeps
                .borrow_mut()
                .push(SweepMark { bounds, mask, hue });
        };
        Some(
            gpui::canvas(note, |_, (), _, _| {})
                .absolute()
                .bottom_0()
                .left(px(T::S10))
                .right(px(T::S10))
                .h(px(T::BORDER_WIDTH))
                .into_any_element(),
        )
    }
}

#[cfg(feature = "visual-test")]
static BOARD_BODY_DRAWS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(feature = "visual-test")]
static BOARD_MOTION_DRAWS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(feature = "visual-test")]
impl Workbench {
    pub fn visual_board_body_draws() -> usize {
        BOARD_BODY_DRAWS.load(Ordering::Relaxed)
    }
    pub fn visual_board_motion_draws() -> usize {
        BOARD_MOTION_DRAWS.load(Ordering::Relaxed)
    }
    pub fn visual_board_marks_count(&self) -> (usize, usize) {
        let Some(marks) = self.board_marks() else {
            return (0, 0);
        };
        let halos = marks.halos.borrow().iter().filter(|h| h.shown()).count();
        let sweeps = marks.sweeps.borrow().iter().filter(|s| s.shown()).count();
        (halos, sweeps)
    }
    pub fn visual_board_motion_step(&self, cx: &mut gpui::App) {
        let Some(marks) = self.board_marks() else {
            return;
        };
        let Some((_, motion)) = self.board_views() else {
            return;
        };
        marks.motion_tick.set(true);
        motion.update(cx, |_, cx| cx.notify());
    }
    pub fn visual_observe_board_motion(
        &self,
        mut on_notify: impl FnMut() + 'static,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Subscription> {
        let (_, motion) = self.board_views()?;
        Some(cx.observe(&motion, move |_, _, _| on_notify()))
    }
    pub fn visual_observe_board_body(
        &self,
        mut on_notify: impl FnMut() + 'static,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Subscription> {
        let (body, _) = self.board_views()?;
        Some(cx.observe(&body, move |_, _, _| on_notify()))
    }
}
