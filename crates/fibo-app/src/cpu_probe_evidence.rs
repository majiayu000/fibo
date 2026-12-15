//! MOORING_CPU_PROBE: what the window costs, as this process's own CPU time. Phases are
//! comma separated:
//! - `frames-main`, `frames-overview`: one full redraw of that view, drawn 300 times.
//!   Anything that asks for a frame per vsync costs this times the display rate.
//! - `frames-pane`: the frame terminal output asks for: only the shown pane notifies,
//!   so cached views elsewhere may be reused. Drawn 300 times.
//! - `frames-motion`: a frame of the left column's motion, held midway through opening
//!   今天: the sidebar draws, panes are reused. Drawn 300 times.
//! - `frames-arrive`: a frame of the list arriving after the machine it shows changed.
//! - `frames-section`: a frame of 本机's whole section folding under 按机器. Needs a machine in
//!   machines.json, so the gate does not run it: `perf-fixture.py` with MACHINE=1 at prepare.
//! - `frames-rail`: the same machine's rail layout, at rest and with the list arriving.
//! - `frames-scroll`: Agent output scrolling a line a frame, in `cpu_probe_evidence/scroll.rs`.
//! - `quiet-input`: pane notifications after silent PTY input and keys with visible output.
//! - `frames-turning`: the running mark turning, in `cpu_probe_evidence/turning.rs`.
//! - `settings-pane`: settings reuses its layout when a pane draws or a snapshot leaves its
//!   values alone; search, changed settings and preview failures still update visibly.
//! - `frames-plugins`: 设置 › 插件 and the themes with a picture or a see-through window, in
//!   `cpu_probe_evidence/plugins.rs`.
//! - `frames-settings-terminal`: scroll 设置 › 终端 in both directions.
//! - `startup`: from the first line of main to the window's first frame (`open_window`
//!   draws once before it returns), with the workspace loaded and the host connected.
//! - `redraw-check`: not a cost but a check that caching hides nothing: after each of a
//!   few clicks and a host change, a plain frame must match a refreshed one pixel for
//!   pixel (run with `MOORING_NO_CATCH_UP=1`), and the sidebar's catch-up must not
//!   keep the window drawing once nothing changes.
//! - `recognition-check`: a burst of host diagnostics keeps the sidebar cached, while
//!   a change in recognition phase still paints immediately.
//!
//! Frames report retired instructions beside CPU time: on a busy machine the same frame
//! took 1.1 or 2.7 ms, but the same instructions to within 1%.
//! - `spinner:S`, `flood:S`: S seconds of a shown shell printing a status line ten times
//!   a second, or printing as fast as it can.
//!
//! Evidence windows are drawn off screen, so the display link never runs here: rates of
//! real frames are not measured, only the cost of each.
use super::*;
use gpui::WindowHandle;
#[path = "cpu_probe_evidence/ack.rs"]
mod ack;
#[path = "cpu_probe_evidence/decorations.rs"]
mod decorations;
#[path = "cpu_probe_evidence/history.rs"]
mod history;
#[path = "cpu_probe_evidence/isolation.rs"]
mod isolation;
#[path = "cpu_probe_evidence/plugins.rs"]
mod plugins;
#[path = "cpu_probe_evidence/recognition.rs"]
mod recognition;
#[path = "cpu_probe_evidence/scroll.rs"]
mod scroll;
#[path = "cpu_probe_evidence/settings_terminal.rs"]
mod settings_terminal;
#[path = "cpu_probe_evidence/turning.rs"]
mod turning;
#[path = "cpu_probe_evidence/typing.rs"]
mod typing;
use std::time::{Duration, Instant};

pub(super) fn cpu_secs() -> f64 {
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    let t = |v: libc::timeval| v.tv_sec as f64 + v.tv_usec as f64 / 1e6;
    t(u.ru_utime) + t(u.ru_stime)
}

/// Instructions this process retired: unlike CPU time, the same work counts the same
/// on a busy machine, on an efficiency core or at a lower clock.
pub(super) fn instructions() -> u64 {
    // The gate's way to take a virtual machine's path on real hardware, all the way down.
    if std::env::var_os("MOORING_PERF_NO_COUNTER").is_some() {
        return 0;
    }
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let buffer = (&raw mut info).cast::<libc::rusage_info_t>();
    // SAFETY: the kernel writes one rusage_info_v4 into the local handed to it.
    let ok =
        unsafe { libc::proc_pid_rusage(std::process::id() as i32, libc::RUSAGE_INFO_V4, buffer) };
    if ok == 0 { info.ri_instructions } else { 0 }
}

/// When main began and the instructions retired by then; and from there to the first frame.
static MAIN: std::sync::OnceLock<(Instant, u64)> = std::sync::OnceLock::new();
static FIRST_FRAME: std::sync::OnceLock<(Duration, u64)> = std::sync::OnceLock::new();
pub(super) fn mark_main() {
    let _ = MAIN.set((Instant::now(), instructions()));
}
pub(super) fn mark_first_frame() {
    if let Some((at, ins)) = MAIN.get() {
        let _ = FIRST_FRAME.set((at.elapsed(), instructions().saturating_sub(*ins)));
    }
}

/// One click's motion, frame by frame: the clock held midway, so every frame draws all of
/// the group's rows moving, and what the whole click costs at the fastest display rate.
async fn motion_frames(
    handle: WindowHandle<workbench::Workbench>,
    cx: &mut gpui::AsyncApp,
) -> String {
    const KEY: &str = "recent:today";
    let draw = |cx: &mut gpui::AsyncApp| {
        cx.update_window(handle.into(), |_, w, a| w.draw(a).clear(a))
            .unwrap();
    };
    let hold = |ms, cx: &mut gpui::AsyncApp| {
        handle
            .update(cx, |v, _, _| v.visual_hold_motion(ms))
            .unwrap();
    };
    hold(Some(0), cx);
    handle
        .update(cx, |v, _, cx| v.visual_toggle_group(KEY, cx))
        .unwrap();
    draw(cx);
    hold(Some(5000), cx);
    handle
        .update(cx, |v, _, cx| v.visual_motion_frame(cx))
        .unwrap();
    draw(cx);
    assert!(
        !handle
            .update(cx, |v, _, _| v.visual_motion_moving())
            .unwrap()
    );
    handle
        .update(cx, |v, _, cx| v.visual_toggle_group(KEY, cx))
        .unwrap();
    hold(Some(5120), cx);
    assert!(
        handle
            .update(cx, |v, _, _| v.visual_motion_moving())
            .unwrap()
    );
    cx.background_executor()
        .timer(Duration::from_millis(500))
        .await;
    let (cpu, ins) = (cpu_secs(), instructions());
    for _ in 0..300 {
        handle
            .update(cx, |v, _, cx| v.visual_motion_frame(cx))
            .unwrap();
        draw(cx);
    }
    let used = (cpu_secs() - cpu) / 300. * 1000.;
    let ins = (instructions() - ins) as f64 / 300. / 1e6;
    // At rest again: nothing moving, nothing asked for.
    hold(Some(10_000), cx);
    handle
        .update(cx, |v, _, cx| v.visual_motion_frame(cx))
        .unwrap();
    draw(cx);
    assert!(
        !handle
            .update(cx, |v, _, _| v.visual_motion_moving())
            .unwrap()
    );
    hold(None, cx);
    let longest = workbench::Workbench::visual_motion_longest() as f64;
    let frames = longest * 120. / 1000.;
    format!(
        "frames-motion: {used:.2} ms CPU per motion frame, {ins:.2} M instructions; the longest click ({longest:.0} ms) at 120 Hz: {frames:.0} frames, {:.0} ms CPU, {:.0} M instructions",
        used * frames,
        ins * frames
    )
}

async fn arrive_frames(
    handle: WindowHandle<workbench::Workbench>,
    cx: &mut gpui::AsyncApp,
) -> String {
    let hold = |ms, cx: &mut gpui::AsyncApp| {
        handle
            .update(cx, |v, _, _| v.visual_hold_motion(ms))
            .unwrap();
    };
    hold(Some(0), cx);
    handle.update(cx, |v, _, cx| v.visual_arrive(cx)).unwrap();
    hold(Some(90), cx);
    cx.background_executor()
        .timer(Duration::from_millis(500))
        .await;
    let (cpu, ins) = (cpu_secs(), instructions());
    for _ in 0..300 {
        handle
            .update(cx, |v, _, cx| v.visual_motion_frame(cx))
            .unwrap();
        cx.update_window(handle.into(), |_, w, a| w.draw(a).clear(a))
            .unwrap();
    }
    let used = (cpu_secs() - cpu) / 300. * 1000.;
    let ins = (instructions() - ins) as f64 / 300. / 1e6;
    hold(Some(5000), cx);
    handle
        .update(cx, |v, _, cx| v.visual_motion_frame(cx))
        .unwrap();
    cx.update_window(handle.into(), |_, w, a| w.draw(a).clear(a))
        .unwrap();
    assert!(
        !handle
            .update(cx, |v, _, _| v.visual_motion_moving())
            .unwrap()
    );
    hold(None, cx);
    format!("frames-arrive: {used:.2} ms CPU per arriving frame, {ins:.2} M instructions")
}

async fn section_frames(
    handle: WindowHandle<workbench::Workbench>,
    cx: &mut gpui::AsyncApp,
) -> String {
    const KEY: &str = "machine:local";
    let hold = |ms, cx: &mut gpui::AsyncApp| {
        handle
            .update(cx, |v, _, _| v.visual_hold_motion(ms))
            .unwrap();
    };
    let frame = |cx: &mut gpui::AsyncApp| {
        handle
            .update(cx, |v, _, cx| v.visual_motion_frame(cx))
            .unwrap();
        cx.update_window(handle.into(), |_, w, a| w.draw(a).clear(a))
            .unwrap();
    };
    handle
        .update(cx, |v, _, cx| v.visual_choose_preset("machine-fold", cx))
        .unwrap();
    hold(Some(0), cx);
    frame(cx);
    hold(Some(1000), cx);
    frame(cx);
    let (cpu, ins) = (cpu_secs(), instructions());
    for _ in 0..300 {
        frame(cx);
    }
    let rest_ms = (cpu_secs() - cpu) / 300. * 1000.;
    let rest = (instructions() - ins) as f64 / 300. / 1e6;
    handle
        .update(cx, |v, _, cx| v.visual_toggle_group(KEY, cx))
        .unwrap();
    hold(Some(1060), cx);
    let (cpu, ins) = (cpu_secs(), instructions());
    for _ in 0..300 {
        frame(cx);
    }
    let used = (cpu_secs() - cpu) / 300. * 1000.;
    let ins = (instructions() - ins) as f64 / 300. / 1e6;
    hold(None, cx);
    format!(
        "frames-section: {used:.2} ms CPU per folding frame, {ins:.2} M instructions; at rest {rest_ms:.2} ms, {rest:.2} M"
    )
}

async fn rail_frames(
    handle: WindowHandle<workbench::Workbench>,
    cx: &mut gpui::AsyncApp,
) -> String {
    let hold = |ms, cx: &mut gpui::AsyncApp| {
        handle
            .update(cx, |v, _, _| v.visual_hold_motion(ms))
            .unwrap();
    };
    let frame = |cx: &mut gpui::AsyncApp| {
        handle
            .update(cx, |v, _, cx| v.visual_motion_frame(cx))
            .unwrap();
        cx.update_window(handle.into(), |_, w, a| w.draw(a).clear(a))
            .unwrap();
    };
    handle
        .update(cx, |v, _, cx| v.visual_choose_preset("machine-rail", cx))
        .unwrap();
    hold(Some(0), cx);
    frame(cx);
    hold(Some(1000), cx);
    frame(cx);
    let (cpu, ins) = (cpu_secs(), instructions());
    for _ in 0..300 {
        frame(cx);
    }
    let rest_ms = (cpu_secs() - cpu) / 300. * 1000.;
    let rest = (instructions() - ins) as f64 / 300. / 1e6;
    handle.update(cx, |v, _, cx| v.visual_arrive(cx)).unwrap();
    hold(Some(1090), cx);
    let (cpu, ins) = (cpu_secs(), instructions());
    for _ in 0..300 {
        frame(cx);
    }
    let used = (cpu_secs() - cpu) / 300. * 1000.;
    let ins = (instructions() - ins) as f64 / 300. / 1e6;
    hold(None, cx);
    format!(
        "frames-rail: {used:.2} ms CPU arriving, {ins:.2} M instructions; frames-railrest: {rest_ms:.2} ms CPU at rest, {rest:.2} M instructions"
    )
}

pub(super) fn start(
    handle: Option<WindowHandle<workbench::Workbench>>,
    evidence: Option<PathBuf>,
    cx: &mut App,
) -> bool {
    let (Some(handle), Some(directory)) = (handle, evidence) else {
        return false;
    };
    let Ok(plan) = std::env::var("MOORING_CPU_PROBE") else {
        return false;
    };
    cx.spawn(async move |cx| {
        let executor = cx.background_executor().clone();
        let wait = move |ms: u64| executor.timer(Duration::from_millis(ms));
        wait(4000).await;
        std::fs::create_dir_all(&directory).unwrap();
        handle.update(cx, |v, _, cx| v.visual_new_tab(cx)).unwrap();
        wait(2000).await;
        let pane = handle.update(cx, |v, _, _| v.visual_shown_pane()).unwrap();
        let mut rows = Vec::new();
        for phase in plan.split(',') {
            // Each time: the setting is read off the main thread at start, however slowly.
            fibo_core::effect::set_reduce_motion(false);
            let (name, secs) = match phase.split_once(':') {
                Some((n, s)) => (n, s.parse::<u64>().unwrap_or(15)),
                None => (phase, 15),
            };
            let line = if name == "redraw-check" {
                redraw_check(handle, &pane, &directory, cx).await
            } else if name == "blink-check" {
                isolation::blink_check(handle, &pane, cx).await
            } else if name == "board-isolation" {
                isolation::board_isolation(handle, cx).await
            } else if name == "title-check" {
                recognition::title_check(handle, cx)
            } else if name == "recognition-check" {
                recognition::recognition_check(handle, cx)
            } else if name == "typing-check" {
                typing::typing_check(handle, cx)
            } else if name == "history-check" {
                history::run(handle, &directory, cx).await
            } else if name == "coverage-decorations" {
                decorations::run(handle, &pane, &directory, cx).await
            } else if name == "startup" {
                let (wall, ins) = FIRST_FRAME.get().copied().expect("the first frame was marked");
                format!(
                    "{name}: {:.1} ms wall, {:.2} M instructions from main to the first frame",
                    wall.as_secs_f64() * 1000.,
                    ins as f64 / 1e6
                )
            } else if name == "frames-pane" {
                wait(500).await;
                let mut strip = 0;
                let (cpu, at, ins) = (cpu_secs(), Instant::now(), instructions());
                for n in 0..300 {
                    pane.update(cx, |_, cx| cx.notify());
                    cx.update_window(handle.into(), |_, w, a| w.draw(a).clear(a))
                        .unwrap();
                    // The first may carry a change from before the phase.
                    if n == 0 {
                        strip = workbench::Workbench::visual_strip_draws();
                    }
                }
                let used = cpu_secs() - cpu;
                let ins = (instructions() - ins) as f64 / 300. / 1e6;
                // The strip is a cached view: terminal output must not draw it again.
                // Counted over the 299 frames after the first.
                let strip = workbench::Workbench::visual_strip_draws() - strip;
                format!(
                    "{name}: {:.2} ms CPU per pane frame, {ins:.2} M instructions ({:.2} ms wall); at 60 fps {:.0}% of a core; tab strip drew {strip}",
                    used / 300. * 1000.,
                    at.elapsed().as_secs_f64() / 300. * 1000.,
                    used / 300. * 60. * 100.
                )
            } else if name == "frames-changes" {
                changes_frames(handle, &pane, cx).await
            } else if name == "frames-scroll" {
                scroll::run(handle, &pane, cx).await
            } else if name == "quiet-input" {
                ack::run(handle, &pane, cx).await
            } else if name == "frames-turning" {
                turning::run(handle, &directory, cx).await
            } else if name == "frames-board-motion" {
                turning::board_motion(handle, &directory, cx).await
            } else if name == "frames-motion" {
                motion_frames(handle, cx).await
            } else if name == "frames-arrive" {
                arrive_frames(handle, cx).await
            } else if name == "frames-section" {
                section_frames(handle, cx).await
            } else if name == "frames-rail" {
                rail_frames(handle, cx).await
            } else if name == "settings-pane" {
                plugins::pane_behind(handle, &pane, cx).await
            } else if name == "frames-plugins" {
                plugins::run(handle, &pane, &directory, cx).await
            } else if name == "frames-settings-terminal" {
                settings_terminal::run(handle, &directory, cx)
            } else if let Some(view) = name.strip_prefix("frames-") {
                let overview = view == "overview";
                handle
                    .update(cx, |v, w, cx| v.visual_view(overview, w, cx))
                    .unwrap();
                wait(500).await;
                let (cpu, at, ins) = (cpu_secs(), Instant::now(), instructions());
                for _ in 0..300 {
                    cx.update_window(handle.into(), |_, w, a| {
                        w.refresh();
                        w.draw(a).clear(a);
                    })
                    .unwrap();
                }
                let used = cpu_secs() - cpu;
                let ins = (instructions() - ins) as f64 / 300. / 1e6;
                handle
                    .update(cx, |v, w, cx| v.visual_view(false, w, cx))
                    .unwrap();
                format!(
                    "{name}: {:.2} ms CPU per full draw, {ins:.2} M instructions ({:.2} ms wall); at 120 fps {:.0}% of a core",
                    used / 300. * 1000.,
                    at.elapsed().as_secs_f64() / 300. * 1000.,
                    used / 300. * 120. * 100.
                )
            } else {
                let command = match name {
                    "spinner" => {
                        "i=0; while :; do i=$((i+1)); printf '\\r· Thinking… %d tokens' $i; sleep 0.1; done\r"
                    }
                    "flood" => {
                        "while :; do printf 'compiling crate %05d  0123456789 abcdefghij\\n' $RANDOM; done\r"
                    }
                    other => panic!("unknown CPU probe phase {other}"),
                };
                pane.update(cx, |p, cx| p.visual_type(command, cx));
                wait(1500).await;
                let (cpu, at) = (cpu_secs(), Instant::now());
                wait(secs * 1000).await;
                let (used, dt) = (cpu_secs() - cpu, at.elapsed().as_secs_f64());
                pane.update(cx, |p, cx| p.visual_type("\x03\rclear\r", cx));
                wait(1500).await;
                format!("{name}: {:.1}% of a core ({used:.2}s over {dt:.1}s)", used / dt * 100.)
            };
            eprintln!("CPU-PROBE {line}");
            rows.push(line);
        }
        std::fs::write(directory.join("cpu.txt"), rows.join("\n") + "\n").unwrap();
        cx.update(|cx| cx.quit());
    })
    .detach();
    true
}

/// Every change the window shows must be drawn without a full refresh: after each step,
/// a plain frame and a refreshed one are compared pixel for pixel. Terminal output must
/// leave the sidebar's last draw in place.
async fn redraw_check(
    handle: WindowHandle<workbench::Workbench>,
    pane: &gpui::Entity<crate::terminal::pane::Pane>,
    directory: &std::path::Path,
    cx: &mut gpui::AsyncApp,
) -> String {
    let executor = cx.background_executor().clone();
    let wait = move |ms: u64| executor.timer(Duration::from_millis(ms));
    let check = |label: &str, cx: &mut gpui::AsyncApp| {
        let (cached, fresh) = cx
            .update_window(handle.into(), |_, w, app| {
                w.draw(app).clear(app);
                let cached = w.render_to_image().unwrap();
                w.refresh();
                w.draw(app).clear(app);
                (cached, w.render_to_image().unwrap())
            })
            .unwrap();
        let differ = cached
            .pixels()
            .zip(fresh.pixels())
            .filter(|(a, b)| a != b)
            .count();
        if differ > 0 || label.ends_with("rename") {
            cached
                .save(directory.join(format!("redraw-{label}-cached.png")))
                .unwrap();
            fresh
                .save(directory.join(format!("redraw-{label}-fresh.png")))
                .unwrap();
        }
        match differ {
            0 => format!("{label}: same"),
            n => format!("{label}: DIFF {n} px"),
        }
    };
    let frame = |cx: &mut gpui::AsyncApp| {
        cx.update_window(handle.into(), |_, w, app| w.draw(app).clear(app))
            .unwrap();
    };
    // The tab strip reads where its tabs fell in the last layout and draws once more
    // 16 ms later when that moved them (`tab_overflow`); a display link would draw that
    // frame, so draw it here before comparing. A marker coming or going moves the tabs
    // again, and the strip, a cached view, only follows by that timer: a few rounds.
    let settle = async |cx: &mut gpui::AsyncApp| {
        for _ in 0..3 {
            frame(cx);
            wait(50).await;
        }
    };
    settle(cx).await;
    // A jump's ring fades by the clock; held, the plain and the refreshed frame of the
    // focus step draw it alike, so the step still checks that it needs no refresh.
    workbench::Workbench::visual_hold_landing(Some(150));
    let mut lines = vec![check("start", cx)];
    frame(cx);
    let drawn = |cx: &mut gpui::AsyncApp| {
        handle
            .update(cx, |v, _, cx| v.visual_sidebar_drawn(cx))
            .unwrap()
    };
    let before = drawn(cx);
    for _ in 0..30 {
        pane.update(cx, |_, cx| cx.notify());
        frame(cx);
    }
    let kept = before.is_some() && drawn(cx) == before;
    lines.push(format!("pane-frames: sidebar kept its draw {kept}"));
    pane.update(cx, |p, cx| p.visual_type("echo redraw-check\r", cx));
    wait(800).await;
    settle(cx).await;
    lines.push(check("pane-output", cx));
    for step in [
        "collapse",
        "expand",
        "filter",
        "unfilter",
        "focus",
        "tab-switch",
        "tab-rename",
        "pick-space",
        "rename",
    ] {
        handle
            .update(cx, |v, w, cx| v.visual_redraw_step(step, w, cx))
            .unwrap();
        if step.ends_with("rename") {
            let mut back = false;
            for _ in 0..100 {
                wait(100).await;
                back = handle.update(cx, |v, _, _| v.visual_renamed(step)).unwrap();
                if back {
                    break;
                }
            }
            lines.push(format!("{step} came back {back}"));
        } else {
            wait(300).await;
        }
        settle(cx).await;
        lines.push(check(step, cx));
    }
    // Terminal output for 2.5 s: the sidebar catches up about once a second.
    let mut draws = 0;
    let mut last = drawn(cx);
    for _ in 0..25 {
        pane.update(cx, |_, cx| cx.notify());
        frame(cx);
        wait(100).await;
        let now = drawn(cx);
        draws += usize::from(now != last);
        last = now;
    }
    lines.push(format!("sidebar draws over 2.5 s of pane frames: {draws}"));
    // Then quiet. The sidebar draws, one pane frame sets a catch-up, and from then on a
    // frame is drawn only when a catch-up fires, as the display link would: the catch-up's
    // own frame must not set the next one.
    let catch_ups = |cx: &mut gpui::AsyncApp| {
        handle
            .update(cx, |v, _, cx| v.visual_catch_ups(cx))
            .unwrap()
    };
    handle
        .update(cx, |v, _, cx| v.visual_ask_sidebar(cx))
        .unwrap();
    frame(cx);
    let (start, .., chained_start) = catch_ups(cx);
    pane.update(cx, |_, cx| cx.notify());
    frame(cx);
    let mut was_due = catch_ups(cx).2;
    for _ in 0..50 {
        wait(100).await;
        let due = catch_ups(cx).2;
        if was_due && !due {
            frame(cx);
        }
        was_due = catch_ups(cx).2;
    }
    let (end, .., chained) = catch_ups(cx);
    lines.push(format!(
        "catch-ups after one pane frame and 5 quiet s: {} (1 expected); set by a catch-up's own frame: {}",
        end - start,
        chained - chained_start
    ));
    // Pixel comparisons hold the clock. Restart the same jump with a real clock,
    // then force a draw after it expires so this also works without a display link.
    use workbench::Workbench;
    Workbench::visual_hold_landing(None);
    let before = Workbench::visual_landing_frame_requests();
    handle
        .update(cx, |v, w, cx| v.visual_redraw_step("focus", w, cx))
        .unwrap();
    frame(cx);
    let active = Workbench::visual_landing_frame_requests() > before;
    wait(1_000).await;
    let expired = handle
        .update(cx, |v, _, _| v.visual_landing().is_none())
        .unwrap();
    let before = Workbench::visual_landing_frame_requests();
    cx.update_window(handle.into(), |_, w, app| {
        w.refresh();
        w.draw(app).clear(app);
    })
    .unwrap();
    let requested = Workbench::visual_landing_frame_requests() - before;
    lines.push(format!(
        "focus ring: active {active}, expired {expired}, extra frames {requested}"
    ));
    let line = lines.join("; ");
    eprintln!("CPU-PROBE redraw-check {line}");
    format!("redraw-check: {line}")
}

/// A turn of thousands of files with 看改动 open. The frame terminal output asks for: the panel
/// is a cached view, so it should add almost nothing and must not draw again. And the panel
/// drawing itself, as it does when scrolled: that must not grow with the number of files.
async fn changes_frames(
    handle: WindowHandle<workbench::Workbench>,
    pane: &gpui::Entity<crate::terminal::pane::Pane>,
    cx: &mut gpui::AsyncApp,
) -> String {
    use fibo_core::turn_diff::{Composer, Disk, Edit, TurnChanges, unrecorded};
    let text: String = (0..500)
        .map(|i| format!("    let line_{i} = compute({i}, \"这一行有中文\");\n"))
        .collect();
    let mut sum = Composer::default();
    sum.apply(Edit::Created(text));
    let first = sum.finish_as("/tmp/fixture/module.rs", Disk::Same);
    let files = (0..5000)
        .map(|i| {
            let mut file = unrecorded(&format!("/tmp/fixture/group_{}/file_{i}.rs", i % 40), 12, 3);
            file.edits = 1;
            file
        })
        .collect();
    let changes = TurnChanges {
        files,
        ..Default::default()
    };
    let terminal = handle
        .update(cx, |v, _, _| v.visual_shown_terminal())
        .unwrap();
    handle
        .update(cx, |v, _, cx| {
            v.visual_changes_show(&terminal, changes, first, cx)
        })
        .unwrap();
    let executor = cx.background_executor().clone();
    executor.timer(Duration::from_millis(500)).await;
    cx.update_window(handle.into(), |_, w, a| w.draw(a).clear(a))
        .unwrap();
    let drawn = handle
        .update(cx, |v, w, a| v.visual_changes(&terminal, w, a).drew)
        .unwrap();
    let (cpu, ins) = (cpu_secs(), instructions());
    for _ in 0..300 {
        pane.update(cx, |_, cx| cx.notify());
        cx.update_window(handle.into(), |_, w, a| w.draw(a).clear(a))
            .unwrap();
    }
    let used = cpu_secs() - cpu;
    let ins = (instructions() - ins) as f64 / 300. / 1e6;
    let drew = handle
        .update(cx, |v, w, a| v.visual_changes(&terminal, w, a).drew)
        .unwrap();
    let (draw_cpu, draw_ins) = (cpu_secs(), instructions());
    for _ in 0..100 {
        handle
            .update(cx, |v, _, cx| v.visual_changes_poke(&terminal, cx))
            .unwrap();
        cx.update_window(handle.into(), |_, w, a| w.draw(a).clear(a))
            .unwrap();
    }
    let draw_used = cpu_secs() - draw_cpu;
    let draw_ins = (instructions() - draw_ins) as f64 / 100. / 1e6;
    handle
        .update(cx, |v, w, cx| v.close_changes(&terminal, w, cx))
        .unwrap();
    format!(
        "frames-changes: {:.2} ms CPU per pane frame, {ins:.2} M instructions; drawn before {drawn}; drew again {}\nframes-changesdraw: {:.2} ms CPU per panel draw, {draw_ins:.2} M instructions",
        used / 300. * 1000.,
        drew - drawn,
        draw_used / 100. * 1000.,
    )
}
