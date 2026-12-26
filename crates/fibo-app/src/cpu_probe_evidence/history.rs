use super::*;
use workbench::Workbench;

type Handle = WindowHandle<Workbench>;

fn frame(handle: Handle, cx: &mut gpui::AsyncApp) {
    cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
}

fn snapshot(handle: Handle, cx: &mut gpui::AsyncApp) -> image::RgbaImage {
    cx.update_window(handle.into(), |_, w, _| w.render_to_image().unwrap())
        .unwrap()
}

/// Rows out of sight are skipped, and what is in sight looks as it does with all of them
/// built. One line of result for each place the list is scrolled to.
fn same_in_view(
    handle: Handle,
    directory: &std::path::Path,
    list: &str,
    skipped: fn() -> usize,
    cx: &mut gpui::AsyncApp,
) -> Vec<String> {
    let max = handle
        .update(cx, |v, _, _| v.visual_list_scroll().2)
        .unwrap();
    assert!(max > 500., "the {list} must extend below the viewport");
    let mut rows = vec![];
    for (name, offset) in [("top", 0.), ("middle", max * 0.6), ("bottom", max)] {
        let capture = |full, cx: &mut gpui::AsyncApp| {
            handle
                .update(cx, |v, _, cx| v.visual_set_list_scroll(0., cx))
                .unwrap();
            frame(handle, cx);
            Workbench::visual_full_history(full);
            handle
                .update(cx, |v, _, cx| v.visual_set_list_scroll(offset, cx))
                .unwrap();
            frame(handle, cx);
            let skipped = skipped();
            let geometry = handle
                .update(cx, |v, _, _| (v.visual_list_scroll(), v.visual_list_rows()))
                .unwrap();
            (snapshot(handle, cx), skipped, geometry)
        };
        // At the same offset, force both paths to run through the sidebar. The test
        // covers the first frame after the jump, when no row at the new offset is cached.
        let (whole, _, a) = capture(true, cx);
        let (lazy, skipped, b) = capture(false, cx);
        assert_eq!(whole.dimensions(), lazy.dimensions());
        let pixels = whole
            .pixels()
            .zip(lazy.pixels())
            .filter(|(x, y)| x != y)
            .count();
        if pixels > 0 || a != b {
            whole
                .save(directory.join(format!("{list}-{name}-full.png")))
                .unwrap();
            lazy.save(directory.join(format!("{list}-{name}-visible.png")))
                .unwrap();
        }
        assert!(skipped > 0, "{list} {name}: no row was outside the clip");
        assert_eq!(a, b, "{list} {name}: row positions or scroll changed");
        assert_eq!(pixels, 0, "{list} {name}: pixels changed");
        let cost = |full, cx: &mut gpui::AsyncApp| {
            Workbench::visual_full_history(full);
            let at = instructions();
            for _ in 0..12 {
                handle
                    .update(cx, |v, _, cx| v.visual_set_list_scroll(offset, cx))
                    .unwrap();
                frame(handle, cx);
            }
            (instructions() - at) as f64 / 12e6
        };
        let before = cost(true, cx);
        let after = cost(false, cx);
        let after = (after + cost(false, cx)) / 2.;
        let before = (before + cost(true, cx)) / 2.;
        rows.push(format!("{name} {skipped} skipped, {pixels} differing pixels, {before:.2} -> {after:.2} M instructions"));
    }
    rows
}

pub(super) async fn run(
    handle: Handle,
    directory: &std::path::Path,
    cx: &mut gpui::AsyncApp,
) -> String {
    let (base, active, history) = handle
        .update(cx, |v, window, cx| v.visual_history_fixture(window, cx))
        .unwrap();
    cx.background_executor()
        .timer(Duration::from_millis(600))
        .await;
    handle
        .update(cx, |v, _, cx| v.visual_history_apply(base.clone(), cx))
        .unwrap();
    frame(handle, cx);
    let mut changed = base.clone();
    Workbench::visual_history_waiting(&mut changed, &active);
    handle
        .update(cx, |v, _, cx| v.visual_history_apply(changed.clone(), cx))
        .unwrap();
    frame(handle, cx);
    let rows = same_in_view(
        handle,
        directory,
        "history",
        || Workbench::visual_offscreen_rows().0,
        cx,
    );
    // The row with an open summary can change height and must keep its normal layout.
    handle
        .update(cx, |v, _, cx| {
            v.visual_history_expand(&history, cx);
        })
        .unwrap();
    frame(handle, cx);
    let top = handle
        .update(cx, |v, _, _| {
            v.visual_list_rows()
                .into_iter()
                .find(|row| row.0 == history)
                .unwrap()
                .1
        })
        .unwrap();
    let offset = (top - 24.).max(0.);
    handle
        .update(cx, |v, _, cx| v.visual_set_list_scroll(offset, cx))
        .unwrap();
    frame(handle, cx);
    let previous = snapshot(handle, cx);
    std::sync::Arc::make_mut(changed.content.get_mut(&history).unwrap()).last_reply =
        "Updated summary from the fixture".into();
    handle
        .update(cx, |v, _, cx| v.visual_history_apply(changed, cx))
        .unwrap();
    frame(handle, cx);
    let summary = snapshot(handle, cx);
    let changed_pixels = previous
        .pixels()
        .zip(summary.pixels())
        .filter(|(a, b)| a != b)
        .count();
    assert!(changed_pixels > 0, "history summary remained stale");
    Workbench::visual_full_history(true);
    handle
        .update(cx, |v, _, cx| v.visual_set_list_scroll(offset, cx))
        .unwrap();
    frame(handle, cx);
    let reference = snapshot(handle, cx);
    assert!(
        summary.pixels().eq(reference.pixels()),
        "open history summary differs"
    );
    Workbench::visual_full_history(false);
    let need = need_rows(handle, directory, base, cx);
    format!(
        "history-check: {}; expanded summary updated {changed_pixels} px; 要你处理 {need}",
        rows.join("; ")
    )
}

/// 要你处理 is as long as history once every cut-off turn counts (#876), and is built as
/// history is. Its rows out of sight must still be where Tab stops and what Return opens.
fn need_rows(
    handle: Handle,
    directory: &std::path::Path,
    mut w: Workspace,
    cx: &mut gpui::AsyncApp,
) -> String {
    Workbench::visual_need_rows(&mut w);
    let show = |w: &Workspace, cx: &mut gpui::AsyncApp| {
        handle
            .update(cx, |v, _, cx| {
                v.visual_history_apply(w.clone(), cx);
                v.visual_set_list_scroll(0., cx);
            })
            .unwrap();
        frame(handle, cx);
    };
    show(&w, cx);
    let rows = same_in_view(
        handle,
        directory,
        "need",
        || Workbench::visual_offscreen_rows().1,
        cx,
    );
    let walk = |full, w: &Workspace, cx: &mut gpui::AsyncApp| {
        Workbench::visual_full_history(full);
        show(w, cx);
        let (history, need) = Workbench::visual_offscreen_rows();
        let walk = handle
            .update(cx, |v, window, cx| v.visual_tab_walk(window, cx))
            .unwrap();
        (walk, history, need)
    };
    let (whole, ..) = walk(true, &w, cx);
    let (lazy, history, need) = walk(false, &w, cx);
    // Only history out of sight is passed by.
    let kept: Vec<_> = whole
        .iter()
        .filter(|at| lazy.contains(at))
        .cloned()
        .collect();
    assert!(need > 0, "no row of 要你处理 was out of sight");
    assert!(kept == lazy, "Tab stops in another order");
    assert_eq!(whole.len() - lazy.len(), history, "Tab misses a row");
    // The last row's place in that order is the one that goes when the row does.
    let now = fibo_core::content::now();
    let last = handle
        .update(cx, |v, _, _| v.visual_list_rows())
        .unwrap()
        .into_iter()
        .map(|row| row.0)
        .rfind(|id| {
            let row = w.agent_sessions.iter().find(|s| &s.id == id);
            row.is_some_and(|s| fibo_core::status::needs_you(&w, s, now))
        })
        .expect("a row of 要你处理");
    let mut without = w.clone();
    (without.agent_sessions.iter_mut())
        .find(|s| s.id == last)
        .unwrap()
        .outcome = fibo_core::model::Outcome::Completed;
    let (fewer, ..) = walk(false, &without, cx);
    let at = (lazy.iter())
        .position(|at| !fewer.contains(at))
        .expect("a stop for the last row");
    let (again, ..) = walk(false, &w, cx);
    handle
        .update(cx, |_, window, cx| window.focus(&again[at], cx))
        .unwrap();
    let before = handle.update(cx, |v, _, cx| v.visual_in_front(cx)).unwrap();
    assert_ne!(before.as_ref(), Some(&last));
    press_return(handle, cx);
    let after = handle.update(cx, |v, _, cx| v.visual_in_front(cx)).unwrap();
    assert_eq!(after, Some(last), "Return on a row out of sight");
    format!(
        "{}; Tab stops {} of {}, Return opened the last row",
        rows.join("; "),
        lazy.len(),
        whole.len()
    )
}

fn press_return(handle: Handle, cx: &mut gpui::AsyncApp) {
    use gpui::{InputEvent, KeyDownEvent, KeyUpEvent};
    let keystroke = gpui::Keystroke::parse("enter").unwrap();
    for event in [
        KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        }
        .to_platform_input(),
        KeyUpEvent { keystroke }.to_platform_input(),
    ] {
        frame(handle, cx);
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_event(event, cx)
        })
        .unwrap();
    }
}
