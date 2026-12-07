//! The large coverage fixture's shell hook and pane decoration run through their regular
//! plugin paths. A due decoration can change its title without redrawing the sidebar.
use super::*;
use gpui::Entity;
use workbench::Workbench;

pub(super) async fn run(
    handle: WindowHandle<Workbench>,
    pane: &Entity<terminal::pane::Pane>,
    directory: &std::path::Path,
    cx: &mut gpui::AsyncApp,
) -> String {
    let home = PathBuf::from(std::env::var_os("HOME").expect("the fixture home"));
    let executor = cx.background_executor().clone();
    let wait = move || executor.timer(Duration::from_millis(100));
    let draw = |cx: &mut gpui::AsyncApp| {
        cx.update_window(handle.into(), |_, w, app| w.draw(app).clear(app))
            .unwrap();
    };
    let title = |cx: &mut gpui::AsyncApp| {
        handle
            .update(cx, |v, _, cx| v.visual_decorations(cx).0)
            .unwrap()
    };
    let picture = |cx: &mut gpui::AsyncApp| {
        cx.update_window(handle.into(), |_, w, _| w.render_to_image().unwrap())
            .unwrap()
    };
    let sidebar = |cx: &mut gpui::AsyncApp| {
        handle
            .update(cx, |v, _, cx| v.visual_sidebar_drawn(cx))
            .unwrap()
    };

    pane.update(cx, |p, cx| p.visual_type("true\r", cx));
    let hook = home.join("perf-coverage-hooks.jsonl");
    for _ in 0..30 {
        draw(cx);
        if hook.metadata().is_ok_and(|m| m.len() > 0) {
            break;
        }
        wait().await;
    }
    assert!(
        hook.metadata().is_ok_and(|m| m.len() > 0),
        "shell hook did not run"
    );
    // Let the command's output and its status finish drawing before the idle check.
    for _ in 0..6 {
        wait().await;
        draw(cx);
    }
    assert_eq!(title(cx), ["Perf coverage ready"]);
    let before = picture(cx);
    before.save(directory.join("decoration-ready.png")).unwrap();
    let last_sidebar = sidebar(cx).expect("the sidebar drew");
    let strip = Workbench::visual_strip_draws();

    std::fs::write(
        home.join("perf-coverage-title"),
        "Perf coverage refreshed\n",
    )
    .unwrap();
    for _ in 0..60 {
        // Only draw what the app invalidated. A full refresh would hide spare redraws.
        wait().await;
        draw(cx);
        if title(cx) == ["Perf coverage refreshed"] {
            break;
        }
    }
    assert_eq!(title(cx), ["Perf coverage refreshed"]);
    draw(cx);
    let after = picture(cx);
    after
        .save(directory.join("decoration-refreshed.png"))
        .unwrap();
    let pixels = before
        .pixels()
        .zip(after.pixels())
        .filter(|(a, b)| a != b)
        .count();
    assert!(pixels > 0, "the decoration did not change the drawn frame");
    assert_eq!(
        sidebar(cx),
        Some(last_sidebar),
        "decoration redrew the sidebar"
    );
    let strip_draws = Workbench::visual_strip_draws() - strip;
    assert_eq!(strip_draws, 0, "decoration redrew the tab strip");
    format!(
        "coverage-decorations: title refreshed, {pixels} pixels changed, sidebar redrew 0, tab strip redrew {strip_draws}"
    )
}
