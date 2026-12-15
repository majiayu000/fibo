//! Deterministic isolation probes for the window performance gate:
//! - `blink-check`: default `cursor_blink: true` on a focused idle terminal must flip
//!   visibly at 600 ms without waking `Workbench`, `Pane` observers, `CATCH_UP`,
//!   `SidebarView`, `TabStripView`, or non-blink pane renders.
//! - `board-isolation`: 20 Hz `BoardMotionView` ticks on the overview board with active
//!   Needs and Running cards must animate visibly while `SidebarView`, `TabStripView`,
//!   `BoardBodyView`, `Workbench` notifies, and `CATCH_UP` stay at 0.
use super::*;
use crate::{terminal::pane::Pane, workbench::Workbench};
use std::{cell::Cell, rc::Rc};

struct ActiveGuard(bool);
impl ActiveGuard {
    fn hold() -> Self {
        Self(crate::ui::visual_hold_window_active(true))
    }
}
impl Drop for ActiveGuard {
    fn drop(&mut self) {
        crate::ui::visual_hold_window_active(self.0);
    }
}

pub(super) async fn blink_check(
    handle: WindowHandle<Workbench>,
    pane: &gpui::Entity<Pane>,
    cx: &mut gpui::AsyncApp,
) -> String {
    use gpui::Focusable;

    let active = ActiveGuard::hold();
    let executor = cx.background_executor().clone();
    let wait = move |ms: u64| executor.timer(Duration::from_millis(ms));
    let draw = |cx: &mut gpui::AsyncApp| {
        cx.update_window(handle.into(), |_, w, a| w.draw(a).clear(a))
            .unwrap();
    };
    let shot = |cx: &mut gpui::AsyncApp| {
        cx.update_window(handle.into(), |_, w, _| w.render_to_image().unwrap())
            .unwrap()
    };

    let cursor_blink = crate::ui::terminal_text::current().cursor_blink;
    assert!(
        cursor_blink,
        "blink-check requires default cursor_blink=true"
    );

    handle
        .update(cx, |_, window, cx| {
            window.focus(&pane.focus_handle(cx), cx);
        })
        .unwrap();

    // Wait past the new pane's 3 s loading-note timers and settle tab overflow + initial cwd RPC.
    wait(1_500).await;
    let ready_at = Instant::now();
    for round in 0..40 {
        draw(cx);
        wait(50).await;
        if round >= 3 && pane.read_with(cx, |p, _| p.visual_first_screen()) {
            break;
        }
        assert!(
            ready_at.elapsed() < Duration::from_secs(10),
            "blink-check pane never painted its first screen"
        );
    }

    // Drain any CATCH_UP scheduled during startup/settle before the quiet measurement window.
    let drain_at = Instant::now();
    while handle
        .update(cx, |v, _, cx| v.visual_catch_ups(cx).2)
        .unwrap()
        && drain_at.elapsed() < Duration::from_millis(1_300)
    {
        wait(25).await;
    }
    handle
        .update(cx, |v, _, cx| v.visual_ask_sidebar(cx))
        .unwrap();
    draw(cx);
    assert!(
        !handle
            .update(cx, |v, _, cx| v.visual_catch_ups(cx).2)
            .unwrap(),
        "stale CATCH_UP remained pending before blink-check"
    );
    assert!(
        pane.read_with(cx, |p, _| p.visual_blink_active()),
        "focused idle terminal did not start its 600 ms cursor blink timer"
    );

    let before_img = shot(cx);
    let initial_blink_on = pane.read_with(cx, |p, _| p.visual_blink_on());
    let blink_tick = pane.read_with(cx, |p, _| p.visual_blink_tick());

    let blink_ticks = Rc::new(Cell::new(0usize));
    let pane_notifies = Rc::new(Cell::new(0usize));
    let workbench_notifies = Rc::new(Cell::new(0usize));
    let sidebar_notifies = Rc::new(Cell::new(0usize));
    let strip_notifies = Rc::new(Cell::new(0usize));

    let subs = handle
        .update(cx, |v, _, cx| {
            let bt = blink_ticks.clone();
            let pn = pane_notifies.clone();
            let wn = workbench_notifies.clone();
            let sn = sidebar_notifies.clone();
            let tn = strip_notifies.clone();
            let wb = cx.entity();
            let mut list = vec![
                cx.observe(&blink_tick, move |_, _, _| bt.set(bt.get() + 1)),
                cx.observe(pane, move |_, _, _| pn.set(pn.get() + 1)),
                cx.observe(&wb, move |_, _, _| wn.set(wn.get() + 1)),
            ];
            if let Some(sub) = v.visual_observe_sidebar(move || sn.set(sn.get() + 1), cx) {
                list.push(sub);
            }
            if let Some(sub) = v.visual_observe_strip(move || tn.set(tn.get() + 1), cx) {
                list.push(sub);
            }
            list
        })
        .unwrap();

    let sidebar_start = Workbench::visual_sidebar_draws();
    let strip_start = Workbench::visual_strip_draws();
    let pane_changed_start = Workbench::visual_pane_changed_count();
    let catch_ups_start = handle
        .update(cx, |v, _, cx| v.visual_catch_ups(cx).0)
        .unwrap();
    let non_blink_start = Pane::visual_non_blink_renders();

    let other_epoch = || {
        pane_notifies.get()
            + workbench_notifies.get()
            + sidebar_notifies.get()
            + strip_notifies.get()
    };
    let mut seen_blink = blink_ticks.get();
    let mut seen_blink_renders = Pane::visual_blink_renders();
    let mut seen_other = other_epoch();
    let mut cursor_px = 0usize;
    let started = Instant::now();
    // 2.2 s spans at least three 600 ms cursor blink phases and two 1 s CATCH_UP periods.
    // On runners with a display link, GPUI paints the dirty blink frame automatically;
    // only drive `draw(cx)` manually if the blink tick has not already been painted, so
    // we never inject a duplicate unsolicited draw after `blink_only` was consumed.
    while started.elapsed() < Duration::from_millis(2_200) {
        wait(25).await;
        let now_blink = blink_ticks.get();
        let now_other = other_epoch();
        let mut painted = false;
        if now_other != seen_other {
            seen_other = now_other;
            draw(cx);
            painted = true;
        }
        if now_blink != seen_blink {
            seen_blink = now_blink;
            if Pane::visual_blink_renders() == seen_blink_renders {
                draw(cx);
            }
            seen_blink_renders = Pane::visual_blink_renders();
            painted = true;
        }
        if painted
            && cursor_px == 0
            && pane.read_with(cx, |p, _| p.visual_blink_on()) != initial_blink_on
        {
            let flipped = shot(cx);
            cursor_px = before_img
                .pixels()
                .zip(flipped.pixels())
                .filter(|(a, b)| a != b)
                .count();
        }
    }
    if other_epoch() != seen_other
        || (blink_ticks.get() != seen_blink && Pane::visual_blink_renders() == seen_blink_renders)
    {
        draw(cx);
    }

    drop(subs);

    let flips = blink_ticks.get();
    let sidebar_draws = Workbench::visual_sidebar_draws() - sidebar_start;
    let strip_draws = Workbench::visual_strip_draws() - strip_start;
    let workbench_notifies = workbench_notifies.get();
    let pane_notifies = pane_notifies.get();
    let pane_changed = Workbench::visual_pane_changed_count() - pane_changed_start;
    let catch_ups = handle
        .update(cx, |v, _, cx| v.visual_catch_ups(cx).0)
        .unwrap()
        - catch_ups_start;
    let non_blink_renders = Pane::visual_non_blink_renders() - non_blink_start;
    drop(active);
    draw(cx);

    format!(
        "blink-check: cursor_blink {cursor_blink}; flips {flips}; cursor px {cursor_px}; sidebar draws {sidebar_draws}; strip draws {strip_draws}; workbench notifies {workbench_notifies}; pane notifies {pane_notifies}; pane_changed {pane_changed}; catch-ups {catch_ups}; non-blink pane renders {non_blink_renders}"
    )
}

pub(super) async fn board_isolation(
    handle: WindowHandle<Workbench>,
    cx: &mut gpui::AsyncApp,
) -> String {
    let _active = ActiveGuard::hold();
    let executor = cx.background_executor().clone();
    let wait = move |ms: u64| executor.timer(Duration::from_millis(ms));
    let draw = |cx: &mut gpui::AsyncApp| {
        cx.update_window(handle.into(), |_, w, a| w.draw(a).clear(a))
            .unwrap();
    };
    let refreshed = |cx: &mut gpui::AsyncApp| {
        cx.update_window(handle.into(), |_, w, a| {
            w.refresh();
            w.draw(a).clear(a);
        })
        .unwrap();
    };
    let shot = |cx: &mut gpui::AsyncApp| {
        cx.update_window(handle.into(), |_, w, _| w.render_to_image().unwrap())
            .unwrap()
    };

    cx.update(|a| crate::ui::running_spin::choose(false, a).unwrap());
    // Wait past the probe's newly opened tab's 3 s loading-note timer so it does not fire
    // a background Pane::notify() -> pane_changed() mid-measurement.
    wait(1_500).await;
    handle
        .update(cx, |v, _, cx| v.visual_turning_board(false, cx))
        .unwrap();
    refreshed(cx);
    for _ in 0..3 {
        wait(50).await;
        draw(cx);
    }

    let workbench_notifies = Rc::new(Cell::new(0usize));
    let motion_notifies = Rc::new(Cell::new(0usize));
    let body_notifies = Rc::new(Cell::new(0usize));
    let sidebar_notifies = Rc::new(Cell::new(0usize));
    let strip_notifies = Rc::new(Cell::new(0usize));

    let subs = handle
        .update(cx, |v, _, cx| {
            let wn = workbench_notifies.clone();
            let mn = motion_notifies.clone();
            let bn = body_notifies.clone();
            let sn = sidebar_notifies.clone();
            let tn = strip_notifies.clone();
            let wb = cx.entity();
            let mut list = vec![cx.observe(&wb, move |_, _, _| wn.set(wn.get() + 1))];
            if let Some(sub) = v.visual_observe_board_motion(move || mn.set(mn.get() + 1), cx) {
                list.push(sub);
            }
            if let Some(sub) = v.visual_observe_board_body(move || bn.set(bn.get() + 1), cx) {
                list.push(sub);
            }
            if let Some(sub) = v.visual_observe_sidebar(move || sn.set(sn.get() + 1), cx) {
                list.push(sub);
            }
            if let Some(sub) = v.visual_observe_strip(move || tn.set(tn.get() + 1), cx) {
                list.push(sub);
            }
            list
        })
        .unwrap();

    // Wait until any earlier CATCH_UP timer has fired so no detached task wakes mid-window.
    let drain_start = Instant::now();
    while handle
        .update(cx, |v, _, cx| v.visual_catch_ups(cx).2)
        .unwrap()
        && drain_start.elapsed() < Duration::from_millis(1_300)
    {
        wait(20).await;
    }
    // Align right after one 1 s TURN_TICK fires and paints: the fresh 1000 ms TURN_TICK
    // then leaves ~700 ms of clean margin for 20 Hz motion checks without any 1 s clock noise.
    workbench_notifies.set(0);
    let pre_align_body = Workbench::visual_board_body_draws();
    let align_start = Instant::now();
    while workbench_notifies.get() == 0 && align_start.elapsed() < Duration::from_millis(1_300) {
        wait(20).await;
    }
    // On runners with a display link, the TURN_TICK frame may already have painted; avoid a
    // second unsolicited draw that would itself schedule a CATCH_UP.
    if Workbench::visual_board_body_draws() == pre_align_body {
        draw(cx);
    }
    assert!(
        !handle
            .update(cx, |v, _, cx| v.visual_catch_ups(cx).2)
            .unwrap(),
        "stale CATCH_UP remained pending before board-isolation"
    );

    let (halos, sweeps) = handle
        .update(cx, |v, _, _| v.visual_board_marks_count())
        .unwrap();

    // Snapshot baselines immediately after the aligned frame.
    workbench_notifies.set(0);
    let sidebar_start = Workbench::visual_sidebar_draws();
    let strip_start = Workbench::visual_strip_draws();
    let body_start = Workbench::visual_board_body_draws();
    let motion_start = Workbench::visual_board_motion_draws();
    let catch_ups_start = handle
        .update(cx, |v, _, cx| v.visual_catch_ups(cx).0)
        .unwrap();
    let before_img = shot(cx);

    // Phase A: 16 synchronous 20 Hz steps (in one main-thread turn each, no display-link race).
    for _ in 0..16 {
        handle
            .update(cx, |v, _, cx| v.visual_board_motion_step(cx))
            .unwrap();
        draw(cx);
    }

    // Phase B: real 50 ms schedule_motion timer ticks (target 4 ticks ~= 200 ms << 1000 ms).
    // Only drive `draw(cx)` if the display link has not already painted the tick, so we never
    // inject an unsolicited draw after `take_motion_tick()` was consumed.
    let mut timer_ticks = 0usize;
    let mut seen_motion = motion_notifies.get();
    let mut seen_motion_draws = Workbench::visual_board_motion_draws();
    let other_epoch = || {
        workbench_notifies.get()
            + body_notifies.get()
            + sidebar_notifies.get()
            + strip_notifies.get()
    };
    let mut seen_other = other_epoch();
    let timer_start = Instant::now();
    while timer_ticks < 4 && timer_start.elapsed() < Duration::from_millis(600) {
        wait(15).await;
        let now_motion = motion_notifies.get();
        let now_other = other_epoch();
        if now_other != seen_other {
            seen_other = now_other;
            draw(cx);
        }
        if now_motion != seen_motion {
            timer_ticks += now_motion.saturating_sub(seen_motion);
            seen_motion = now_motion;
            if Workbench::visual_board_motion_draws() == seen_motion_draws {
                draw(cx);
            }
            seen_motion_draws = Workbench::visual_board_motion_draws();
        }
    }

    let after_img = shot(cx);
    drop(subs);

    let scale = cx
        .update_window(handle.into(), |_, w, _| w.scale_factor())
        .unwrap();
    let sidebar_w = handle
        .update(cx, |v, _, _| v.visual_sidebar_width())
        .unwrap();
    let x0 = (sidebar_w * scale) as u32;
    let y0 = (crate::ui::theme::Theme::TOP * scale) as u32;
    let moved_px = before_img
        .enumerate_pixels()
        .filter(|(x, y, _)| *x >= x0 && *y >= y0)
        .filter(|(x, y, p)| *p != after_img.get_pixel(*x, *y))
        .count();

    let motion_draws = Workbench::visual_board_motion_draws() - motion_start;
    let sidebar_draws = Workbench::visual_sidebar_draws() - sidebar_start;
    let strip_draws = Workbench::visual_strip_draws() - strip_start;
    let board_body_draws = Workbench::visual_board_body_draws() - body_start;
    let workbench_notifies = workbench_notifies.get();
    let catch_ups = handle
        .update(cx, |v, _, cx| v.visual_catch_ups(cx).0)
        .unwrap()
        - catch_ups_start;

    format!(
        "board-isolation: halos {halos}; sweeps {sweeps}; motion draws {motion_draws}; timer ticks {timer_ticks}; moved px {moved_px}; sidebar draws {sidebar_draws}; strip draws {strip_draws}; board body draws {board_body_draws}; workbench notifies {workbench_notifies}; catch-ups {catch_ups}"
    )
}
