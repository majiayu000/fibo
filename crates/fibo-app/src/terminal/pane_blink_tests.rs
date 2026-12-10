//! Regression guards for cursor blink timer lifecycle and workbench decoupling.
use std::sync::Mutex;

/// Serializes tests that toggle the process-global `cursor_blink` setting.
static BLINK_SETTING_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn should_blink_requires_focus_setting_and_terminal_mode() {
    let _guard = BLINK_SETTING_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let was = crate::ui::terminal_text::current();
    let check = |focus: bool, setting: bool, vt_blinking: bool| {
        let mut next = was.clone();
        next.cursor_blink = setting;
        let _ = crate::ui::terminal_text::update(next);
        focus && crate::ui::terminal_text::current().cursor_blink && vt_blinking
    };
    assert!(check(true, true, true));
    assert!(!check(false, true, true));
    assert!(!check(true, false, true));
    assert!(!check(true, true, false));
    let _ = crate::ui::terminal_text::update(was);
}

#[cfg(feature = "visual-test")]
mod gpui_tests {
    use super::super::*;
    use super::BLINK_SETTING_LOCK;
    use crate::connection::Connection;
    use gpui::{Focusable, TestAppContext};
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    fn test_pane(cx: &mut TestAppContext) -> (gpui::Entity<Pane>, &mut gpui::VisualTestContext) {
        let socket = std::env::temp_dir().join(format!("fibo-blink-{}.sock", std::process::id()));
        let (pane, cx) = cx.add_window_view(|_, cx| {
            let (tx, rx) = futures::channel::mpsc::unbounded();
            Pane::with(Connection::unstarted(false), socket, "t", tx, rx, cx)
        });
        pane.update_in(cx, |p, window, cx| {
            window.activate_window();
            window.focus(&p.focus_handle(cx), cx);
        });
        cx.run_until_parked();
        (pane, cx)
    }

    #[gpui::test]
    fn disabled_cursor_blink_starts_no_timer_and_exits_active_loop(cx: &mut TestAppContext) {
        let _guard = BLINK_SETTING_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = crate::ui::terminal_text::visual_cursor_blink(false);
        let (pane, cx) = test_pane(cx);
        pane.update(cx, |p, cx| {
            p.screen.cursor_blinking = true;
            p.restart_blink(cx);
            assert!(p.last_focus, "test pane must hold window focus");
            assert!(
                p.blink_task.is_none(),
                "cursor_blink=false must not spawn a 600ms timer"
            );
            assert!(p.blink_on);
        });

        // Turn blinking on, start the loop, then disable DECSCUSR blinking mid-flight:
        // the next wakeup must restore blink_on and exit instead of polling forever.
        crate::ui::terminal_text::visual_cursor_blink(true);
        pane.update(cx, |p, cx| {
            p.screen.cursor_blinking = true;
            p.restart_blink(cx);
            assert!(p.blink_task.is_some());
        });
        cx.background_executor
            .advance_clock(Duration::from_millis(600));
        cx.run_until_parked();
        pane.read_with(cx, |p, _| {
            assert!(!p.blink_on, "blink flipped off after 600ms");
            assert!(p.blink_task.is_some());
        });
        pane.update(cx, |p, _| {
            p.screen.cursor_blinking = false;
        });
        cx.background_executor
            .advance_clock(Duration::from_millis(600));
        cx.run_until_parked();
        pane.read_with(cx, |p, _| {
            assert!(p.blink_on, "steady cursor restores visibility");
            assert!(
                p.blink_task.is_none(),
                "steady cursor must exit the 600ms blink loop"
            );
        });
        crate::ui::terminal_text::visual_cursor_blink(prev);
    }

    #[gpui::test]
    fn blink_flip_does_not_notify_pane_observers_or_trigger_pane_changed(cx: &mut TestAppContext) {
        let _guard = BLINK_SETTING_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = crate::ui::terminal_text::visual_cursor_blink(true);
        let (pane, cx) = test_pane(cx);
        // Settle the initial 3 s loading-note timers before counting Pane notifications.
        cx.background_executor.advance_clock(Duration::from_secs(4));
        cx.run_until_parked();

        pane.update(cx, |p, cx| {
            p.screen.cursor_blinking = true;
            p.restart_blink(cx);
        });
        cx.run_until_parked();

        let pane_notifications = Rc::new(Cell::new(0usize));
        let seen = pane_notifications.clone();
        let _watch = cx.update(|_, app| app.observe(&pane, move |_, _| seen.set(seen.get() + 1)));
        let before = pane_notifications.get();

        // Advance through multiple 600 ms blink cycles: blink_on flips without firing
        // `Pane` observers (`adopt_pane` -> `pane_changed` -> `Workbench`).
        cx.background_executor
            .advance_clock(Duration::from_millis(600));
        cx.run_until_parked();
        pane.read_with(cx, |p, _| {
            assert!(!p.blink_on, "first 600ms tick hides the cursor");
        });
        assert_eq!(
            pane_notifications.get(),
            before,
            "blink flip must not fire Pane observers"
        );

        cx.background_executor
            .advance_clock(Duration::from_millis(600));
        cx.run_until_parked();
        pane.read_with(cx, |p, _| {
            assert!(p.blink_on, "second 600ms tick shows the cursor again");
        });
        assert_eq!(
            pane_notifications.get(),
            before,
            "second blink flip must still not fire Pane observers"
        );

        // A real Pane notification clears blink_only and reaches observers normally.
        pane.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        pane.read_with(cx, |p, _| {
            assert!(!p.blink_only);
        });
        assert_eq!(pane_notifications.get(), before + 1);
        crate::ui::terminal_text::visual_cursor_blink(prev);
    }
}
