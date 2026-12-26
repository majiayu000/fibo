//! MOORING_UNLINKED_CLICK_EVIDENCE: a click on another machine's 未关联的终端 row opens
//! that terminal. Such a row has no conversation, and its click once did nothing.
use super::*;

pub(super) async fn opens(handle: WindowHandle<workbench::Workbench>, cx: &mut gpui::AsyncApp) {
    let executor = cx.background_executor().clone();
    // The fixture's other machine reports one terminal, `loose`, that no conversation has.
    let mut clicked = false;
    for _ in 0..120 {
        clicked = handle
            .update(cx, |v, window, cx| {
                // A row can arrive while connecting. The pane menu needs a live owner.
                v.visual_machine_rows("me@far").is_some_and(|r| r.0)
                    && v.visual_click_remote_unlinked("loose", window, cx)
            })
            .unwrap();
        if clicked {
            break;
        }
        executor.timer(Duration::from_millis(250)).await;
    }
    assert!(clicked, "the other machine's 未关联的终端 row never showed");
    // The embedded workbench applies the requested focus on its first frame.
    // An offscreen window may not receive a display tick while the test waits.
    cx.update_window(handle.into(), |_, window, app| {
        window.refresh();
        window.draw(app).clear(app);
    })
    .unwrap();
    // Peek on: it floats up. Peek off: that machine's workbench is drawn here, on it.
    let (peek, hosted) = handle
        .update(cx, |v, _, cx| {
            let hosted = v.visual_hosted().and_then(|h| h.read(cx).visual_focused());
            (v.visual_peek_state(), hosted)
        })
        .unwrap();
    let opened = peek.as_ref().is_some_and(|(t, _, _)| t.ends_with(":loose"))
        || hosted.as_deref() == Some("loose");
    assert!(
        opened,
        "the click opened nothing: peek {peek:?}, hosted {hosted:?}"
    );
    handle
        .update(cx, |v, window, cx| {
            v.visual_unlinked_menu(0, "loose", window, cx);
            assert!(v.visual_hosted().unwrap().read(cx).visual_pane_menu_open());
            assert!(!v.visual_pane_menu_open());
            assert!(v.visual_peek_state().is_none());
        })
        .unwrap();
    eprintln!("unlinked click and pane menu PASS: peek {peek:?}, hosted {hosted:?}");
}
