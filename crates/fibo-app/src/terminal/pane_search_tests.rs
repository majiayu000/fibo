//! Scrollback search keyboard handling and asynchronous results.
use super::Pane;
use crate::connection::Connection;
use crate::ui::field::FieldEvent;
use gpui::{Focusable, TestAppContext};

/// A pane whose terminal is still connecting, and stays so: a key that reaches it fails
/// with 「终端尚未恢复」 in `local_error`. A real connection fails against no host: keys
/// typed after that are kept for later (#517) and never show here, and its thread's wake
/// fails the test as not deterministic, or aborts the whole run (#613).
fn pane(cx: &mut TestAppContext) -> (gpui::Entity<Pane>, &mut gpui::VisualTestContext) {
    let socket = std::env::temp_dir().join(format!("fibo-search-{}.sock", std::process::id()));
    let (pane, cx) = cx.add_window_view(|_, cx| {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        Pane::with(Connection::unstarted(false), socket, "t", tx, rx, cx)
    });
    pane.update_in(cx, |p, window, cx| p.open_search(window, cx));
    cx.run_until_parked();
    (pane, cx)
}

#[gpui::test]
fn escape_in_the_search_field_closes_it_and_never_reaches_the_terminal(cx: &mut TestAppContext) {
    let (pane, cx) = pane(cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    pane.update_in(cx, |p, window, cx| {
        assert!(p.search.field.is_none(), "Esc closes the search");
        assert!(
            p.focus_handle(cx).is_focused(window),
            "and hands the keys back to the pane"
        );
        // A key the pane takes for the program fails here with no host behind it.
        assert_eq!(p.local_error, None, "Esc was sent on to the terminal");
    });
}

#[gpui::test]
fn keys_the_search_field_leaves_alone_never_reach_the_terminal(cx: &mut TestAppContext) {
    let (pane, cx) = pane(cx);
    for key in ["up", "down", "tab", "ctrl-c", "ctrl-d", "backspace"] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        pane.read_with(cx, |p, _| {
            assert!(p.search.field.is_some(), "{key} closed the search");
            // A key the pane takes for the program fails here with no host behind it.
            assert_eq!(p.local_error, None, "{key} was sent on to the terminal");
        });
    }
}

#[gpui::test]
fn up_and_down_in_the_search_field_step_through_the_matches(cx: &mut TestAppContext) {
    let (pane, cx) = pane(cx);
    pane.update(cx, |p, _| {
        p.search.matches = (0..3)
            .map(|row| fibo_core::terminal::SearchMatch {
                row,
                col: 0,
                cols: 1,
                line: "needle".into(),
            })
            .collect();
        p.search.current_match = Some(1);
    });
    // The panel's own words: ↑ 上一个, ↓ 下一个; and they wrap as its buttons do.
    for (key, at) in [("up", 0), ("up", 2), ("down", 0), ("down", 1)] {
        cx.simulate_keystrokes(key);
        pane.read_with(cx, |p, _| {
            assert_eq!(p.search.current_match, Some(at), "after {key}");
            assert_eq!(p.local_error, None, "{key} was sent on to the terminal");
        });
    }
}

#[gpui::test]
fn enter_in_the_search_field_finds_rather_than_typing_a_new_line(cx: &mut TestAppContext) {
    let (pane, cx) = pane(cx);
    let field = pane.read_with(cx, |p, _| p.search.field.clone().unwrap());
    field.update(cx, |f, cx| {
        f.set_text("needle");
        cx.notify();
    });
    cx.simulate_keystrokes("enter");
    pane.read_with(cx, |p, cx| {
        assert_eq!(p.search.field.as_ref().unwrap().read(cx).text, "needle");
        assert_eq!(
            p.search.searched.as_deref(),
            Some("needle"),
            "Enter ran the search"
        );
    });
}

fn search_history(marker: &str) -> fibo_core::terminal::Vt {
    let mut vt = fibo_core::terminal::Vt::new(80, 24).unwrap();
    for line in ["first", "middle", "last"] {
        vt.feed(format!("{marker} needle {line}\r\n").as_bytes());
    }
    vt
}

fn queue_restoration_and_manual_search(
    pane: &gpui::Entity<Pane>,
    cx: &mut gpui::VisualTestContext,
) {
    let field = pane.update_in(cx, |p, window, cx| {
        let vt = search_history("same terminal");
        let saved = vt.search("needle").unwrap().remove(0);
        p.connection.state.lock().unwrap().vt = Some(vt);
        p.open_restored_search("needle", true, Some(saved), window, cx);
        assert!(p.search.matches.is_empty(), "Enter will run a fresh query");
        p.search.field.clone().unwrap()
    });
    // Dispatch Enter's field event without draining either worker beforehand.
    field.update(cx, |_, cx| cx.emit(FieldEvent::Submit));
}

#[gpui::test(iterations = 40)]
fn a_manual_search_supersedes_a_restoration_of_the_same_text(cx: &mut TestAppContext) {
    let (pane, cx) = pane(cx);
    queue_restoration_and_manual_search(&pane, cx);
    cx.run_until_parked();
    pane.read_with(cx, |p, _| {
        assert_eq!(p.search.matches.len(), 3);
        assert_eq!(
            p.search.current_match,
            Some(2),
            "an older restoration must not overwrite the manual search's jump to the newest match"
        );
    });
}

#[gpui::test(iterations = 40)]
fn navigation_supersedes_an_outstanding_same_text_result(cx: &mut TestAppContext) {
    let (pane, cx) = pane(cx);
    queue_restoration_and_manual_search(&pane, cx);
    let executor = cx.executor();
    while pane.read_with(cx, |p, _| p.search.matches.is_empty()) {
        assert!(
            executor.tick(),
            "at least one real VT search should complete"
        );
    }
    pane.update(cx, |p, cx| {
        let first = p.search.current_match.unwrap();
        p.step_match(if first == 0 { 1 } else { -1 }, cx);
        assert_eq!(p.search.current_match, Some(1));
    });
    cx.run_until_parked();
    pane.read_with(cx, |p, _| {
        assert_eq!(
            p.search.current_match,
            Some(1),
            "a later worker response must not overwrite the user's navigation"
        );
    });
}

#[gpui::test]
fn a_search_result_cannot_install_from_the_previous_connection(cx: &mut TestAppContext) {
    let (pane, cx) = pane(cx);
    pane.update_in(cx, |p, window, cx| {
        p.connection.state.lock().unwrap().vt = Some(search_history("old connection"));
        p.open_restored_search("needle", true, None, window, cx);
        // Same pane and query, as when it takes over input; skip external connection IO.
        p.connection = Connection::unstarted(false);
        p.connection.state.lock().unwrap().vt = Some(search_history("new connection"));
    });
    cx.run_until_parked();
    pane.read_with(cx, |p, _| {
        assert!(
            p.search.matches.is_empty(),
            "the old connection's hits reached the new pane snapshot: {:?}",
            p.search.matches
        );
    });
    pane.update(cx, |p, cx| p.find_text(cx));
    cx.run_until_parked();
    pane.read_with(cx, |p, _| {
        assert_eq!(p.search.matches.len(), 3);
        assert!(
            p.search
                .matches
                .iter()
                .all(|hit| hit.line.starts_with("new connection needle"))
        );
        assert_eq!(p.search.current_match, Some(2));
    });
}

#[gpui::test]
fn searching_a_snapshot_preserves_scrollback_rows_and_wide_cells(cx: &mut TestAppContext) {
    let (pane, cx) = pane(cx);
    let expected = pane.update_in(cx, |p, window, cx| {
        let mut vt = fibo_core::terminal::Vt::new(40, 3).unwrap();
        vt.feed("a中e\u{301}\r\nsecond\r\nthird\r\nlast中e\u{301}".as_bytes());
        let expected = vt.search("中e\u{301}").unwrap();
        assert_eq!(
            (expected[0].row, expected[0].col, expected[0].cols),
            (0, 1, 3)
        );
        p.connection.state.lock().unwrap().vt = Some(vt);
        p.open_restored_search("中e\u{301}", true, None, window, cx);
        expected
    });
    cx.run_until_parked();
    pane.read_with(cx, |p, _| assert_eq!(p.search.matches, expected));
}

#[gpui::test]
fn editing_while_a_search_runs_discards_the_old_response(cx: &mut TestAppContext) {
    let (pane, cx) = pane(cx);
    pane.update_in(cx, |p, window, cx| {
        p.connection.state.lock().unwrap().vt = Some(search_history("old"));
        p.open_restored_search("needle", true, None, window, cx);
        p.search
            .field
            .as_ref()
            .unwrap()
            .update(cx, |f, _| f.set_text("other"));
    });
    cx.run_until_parked();
    pane.read_with(cx, |p, _| assert!(p.search.matches.is_empty()));
}
