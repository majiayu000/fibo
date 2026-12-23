//! MOORING_REMOTE_BOARD_EVIDENCE: another machine's sessions on the board (multi-machine
//! step 4, direction A). The outer script starts that machine's host with one Codex
//! session waiting for review in terminal `far`. Checks the card shows up in 要你处理,
//! moves to 做完了 when dropped there, that 「＋」 opens a shell in a new tab there, drawn
//! here, and that 「关闭终端」 in a peek of its terminal ends it; saves the board before and
//! after. Run with peek on (the script turns it on).
use super::*;

pub(super) fn start(
    handle: WindowHandle<workbench::Workbench>,
    directory: PathBuf,
    cx: &mut App,
) -> bool {
    cx.set_global(crate::desktop::NoticeProbe::default());
    cx.spawn(async move |cx| {
        let executor = cx.background_executor().clone();
        let wait = move |ms| executor.timer(Duration::from_millis(ms));
        std::fs::create_dir_all(&directory).unwrap();
        let shoot = |name: &str, cx: &mut gpui::AsyncApp| {
            cx.update_window(handle.into(), |_, window, app| {
                window.refresh();
                window.draw(app).clear(app);
                let shot = window.render_to_image().unwrap();
                shot.save(directory.join(name)).unwrap();
            })
            .unwrap();
        };
        let columns = |cx: &mut gpui::AsyncApp| {
            handle
                .update(cx, |v, _, a| v.visual_remote_columns(a))
                .unwrap()
        };
        let alias = handle.update(cx, |v, _, _| v.visual_machine_rows("far2").is_some()).unwrap();
        // The board can show a faded card before the live snapshot joins the queue.
        let online = |cx: &mut gpui::AsyncApp| handle.update(cx, |v, _, _| {
            let ready = |host| v.visual_machine_rows(host).is_some_and(|r| r.0);
            ready("far") && (!alias || ready("far2"))
        }).unwrap();
        for _ in 0..120 {
            wait(250).await;
            if online(cx) && columns(cx).iter().any(|(t, c)| t == "far" && *c == "needs") {
                break;
            }
        }
        assert!(online(cx), "missing live snapshot from the fixture");
        let escape = |cx: &mut gpui::AsyncApp| {
            cx.update_window(handle.into(), |_, w, a| native_escape(w, a)).unwrap();
        };
        let original = handle.update(cx, |v, _, cx| {
            assert_eq!(v.visual_column(cx).0, 1, "expected one sidebar row for the session");
            assert_eq!(v.visual_wants(), 1);
            assert_eq!(v.visual_remote_columns(cx), [("far".to_owned(), "needs")]);
            let tab = v.visual_shown_tab();
            v.visual_show_board(cx);
            tab
        }).unwrap();
        wait(800).await;
        shoot("remote-board.png", cx);
        // 让它修 on that machine's card: offered once its own `gh` has answered, sent to its host.
        if std::env::var("MOORING_FIXTURE_PR").as_deref() == Ok("1") {
            for (step, name) in ["remote-ci-fix.png", "remote-ci-fix-preview.png", "remote-ci-fix-sent.png"].iter().enumerate() {
                let mut there = false;
                for _ in 0..200 {
                    there = handle.update(cx, |v, _, cx| v.visual_remote_ci_fix(step, cx)).unwrap();
                    if there {
                        break;
                    }
                    wait(100).await;
                }
                assert!(there, "{name}: never got there");
                wait(500).await;
                shoot(name, cx);
            }
        }
        if std::env::var("MOORING_FIXTURE_LIMIT").as_deref() == Ok("1") {
            for (step, name) in ["remote-limit.png", "remote-limit-ticked.png", "remote-limit-pass-on.png"].iter().enumerate() {
                let mut there = false;
                for n in 0..200 {
                    there = handle.update(cx, |v, window, cx| v.visual_remote_limit(step, n == 0, window, cx)).unwrap();
                    if there {
                        break;
                    }
                    wait(100).await;
                }
                assert!(there, "{name}: never got there");
                wait(500).await;
                shoot(name, cx);
            }
            eprintln!("remote limit PASS: ticked on its own host, handed over from its own drawer");
            cx.update(|cx| cx.quit());
            return;
        }
        let selected = handle.update(cx, |v, window, cx| v.visual_step_board(window, cx)).unwrap();
        assert_eq!(selected.as_deref(), Some("remote:0:far"), "keyboard skipped far");
        let since = fibo_core::content::now();
        handle.update(cx, |v, _, a| v.visual_board_changes(Some(since - 3600), a)).unwrap();
        assert!(columns(cx).iter().any(|(t, _)| t == "far"), "a changed remote turn was hidden");
        shoot("remote-board-changed.png", cx);
        handle.update(cx, |v, _, a| v.visual_board_changes(Some(since + 1), a)).unwrap();
        assert!(columns(cx).is_empty(), "an unchanged remote turn was counted");
        assert!(!handle.update(cx, |v, _, a| v.visual_remote_review(a)).unwrap());
        handle.update(cx, |v, _, a| v.visual_board_changes(None, a)).unwrap();
        let far = handle
            .update(cx, |v, _, _| v.visual_machine_workbench(0))
            .unwrap()
            .expect("the other machine was never reached");
        assert!(handle.update(cx, |v, _, a| v.visual_remote_review(a)).unwrap(),
            "the visible review did not open on its own machine");
        assert!(far.read_with(cx, |w, _| w.visual_review_log())
            .is_some_and(|log| log.ends_with("far-codex.jsonl")));
        shoot("remote-review.png", cx);
        handle.update(cx, |_, window, cx| {
            far.update(cx, |w, a| w.visual_review("back", window, a));
        }).unwrap();
        wait(300).await;
        assert!(handle.update(cx, |v, _, _| v.visual_board_and_wants().0 && v.visual_hosts().0.is_none()).unwrap(),
            "leaving the queue did not restore the global board");
        assert!(!far.read_with(cx, |w, _| w.visual_board_and_wants().0), "far was left on its own board");

        // Back from a remote queue resumes this board. Leaving it still returns home.
        handle.update(cx, |v, window, cx| {
            assert!(v.visual_shortcut("overview", window, cx));
        }).unwrap();
        wait(300).await;
        shoot("remote-review-leave.png", cx);
        handle.update(cx, |v, _, cx| {
            assert_eq!(v.visual_hosts().0, None, "the queue replaced the board's original host");
            assert!(!v.visual_board_and_wants().0);
            assert_eq!(v.visual_shown_tab(), original);
            v.visual_add_space("s", "", cx);
            v.visual_show_board(cx);
        }).unwrap();
        // An identical local space id must not match a card on far.
        let host = if alias { "far2" } else { "far" };
        handle.update(cx, |v, window, cx| {
            v.visual_narrow_to_space("s", cx);
            assert!(v.visual_remote_columns(cx).is_empty());
            v.visual_narrow_to_space("s", cx);
            assert_eq!(v.visual_remote_columns(cx).len(), 1);
            v.visual_scope_machine(Some(usize::from(alias)), cx);
            v.visual_pick_machine_space(host, "empty", window, cx);
            assert!(v.visual_remote_columns(cx).is_empty());
            assert!(!v.visual_remote_review(cx));
            assert!(v.visual_hosts().0.is_none() && v.visual_board_and_wants().0);
        }).unwrap();
        wait(400).await;
        shoot("remote-empty.png", cx);
        handle.update(cx, |v, window, cx| {
            // Check the empty board's launch destination before starting any Agent.
            assert!(v.enter_board_start_space(cx).is_some());
            assert_eq!(v.visual_shown_space(cx), Some((host.to_owned(), "empty".to_owned())));
            assert_eq!(v.visual_shown_tab(), original);
            v.visual_show_board(cx);
            v.visual_pick_machine_space(host, "s", window, cx);
            assert_eq!(v.visual_remote_columns(cx), [("far".to_owned(), "needs")]);
            assert!(v.visual_hosts().0.is_none() && v.visual_board_and_wants().0);
        }).unwrap();
        wait(400).await;
        shoot("remote-space.png", cx);
        if alias {
            // Enter from the other route, then review on the shared queue's owner.
            handle.update(cx, |v, window, cx| {
                v.visual_scope_machine(None, cx);
                v.visual_show_host("far2", Some("s"), window, cx);
            }).unwrap();
            shoot("remote-alias.png", cx);
            let tab = handle.update(cx, |v, _, cx| {
                let other = v.visual_machine_workbench(1).unwrap();
                let tab = other.read(cx).visual_shown_tab().unwrap();
                assert_eq!(v.visual_lit_rows(cx).len(), 1);
                other.update(cx, |w, a| w.visual_press_board(a));
                tab
            }).unwrap();
            shoot("remote-alias-board.png", cx);
            handle.update(cx, |v, window, cx| {
                assert_eq!(v.visual_step_board(window, cx).as_deref(), Some("remote:0:far"));
                assert!(v.visual_remote_review(cx));
                assert_eq!(v.visual_hosts().0.as_deref(), Some("far"));
            }).unwrap();
            shoot("remote-alias-review.png", cx);
            escape(cx);
            wait(200).await;
            shoot("remote-alias-back.png", cx);
            handle.update(cx, |v, w, cx| {
                assert!(v.visual_hosts().0.is_none() && v.visual_board_and_wants().0);
                assert_eq!(v.visual_overview_state(w, cx).2.as_deref(), Some("s"));
            }).unwrap();
            escape(cx);
            wait(200).await;
            shoot("remote-alias-return.png", cx);
            handle.update(cx, |v, _, cx| {
                assert_eq!(v.visual_hosts().0.as_deref(), Some("far2"));
                assert_eq!(v.visual_hosted().unwrap().read(cx).visual_shown_tab(), Some(tab));
                v.visual_show_board(cx);
            }).unwrap();
        }
        handle
            .update(cx, |v, _, cx| v.visual_settle_remote(0, "far", true, cx))
            .unwrap();
        let mut done = false;
        // The card moves at once; the other machine's next list must keep it there.
        for _ in 0..80 {
            wait(250).await;
            done = columns(cx).iter().any(|(t, c)| t == "far" && *c == "done");
        }
        assert!(done, "dropped on 做完了 but the other machine put it back");
        shoot("remote-board-done.png", cx);

        // Bring a review back on the remote host. Two routes there must yield one
        // scoped notification. The OS boundary is replaced by NoticeProbe.
        assert!(cx.update(|a| a.global::<crate::desktop::NoticeProbe>().0.is_empty()), "startup sent old alerts");
        handle.update(cx, |v, _, cx| v.visual_settle_remote(0, "far", false, cx)).unwrap();
        for _ in 0..80 {
            wait(100).await;
            if cx.update(|a| !a.global::<crate::desktop::NoticeProbe>().0.is_empty()) { break; }
        }
        wait(250).await;
        let alerts = cx.update(|a| a.global::<crate::desktop::NoticeProbe>().0.clone());
        assert_eq!(alerts.len(), 1, "a remote turn should alert once");
        let (route, title) = &alerts[0];
        let (instance, _) = crate::desktop::routed(route).expect("unscoped remote click");
        assert!(title.starts_with("far"));
        handle.update(cx, |v, window, cx| {
            assert!(v.notice_socket(instance, cx).is_some());
            assert!(v.notice_socket("retired", cx).is_none());
            v.visual_set_machine_quiet(0, true, cx);
            if alias {
                assert!(v.notice_socket(instance, cx).is_some(), "the other alias is still online");
                v.visual_set_machine_quiet(1, true, cx);
            }
            assert!(v.notice_socket(instance, cx).is_none(), "a quiet host accepted an action");
            v.visual_set_machine_quiet(0, false, cx);
            if alias {
                v.visual_set_machine_quiet(1, false, cx);
            }
            v.open_notice(route, window, cx);
            assert!(v.visual_hosted().is_some());
        }).unwrap();
        wait(400).await;
        assert_eq!(cx.update(|a| a.global::<crate::desktop::NoticeProbe>().0.len()), 1);
        shoot("remote-notice.png", cx);
        handle.update(cx, |v, _, cx| {
            assert_eq!(v.visual_hosted().unwrap().read(cx).visual_focused().as_deref(), Some("far"));
            v.visual_show_board(cx);
            v.visual_settle_remote(0, "far", true, cx);
        }).unwrap();
        for _ in 0..80 {
            wait(100).await;
            if columns(cx).iter().any(|(t,c)| t == "far" && *c == "done") {break;}
        }
        eprintln!("remote notification PASS: one alert, routed to its own terminal");

        // 「＋」: a shell in a new tab there, that machine drawn here.
        let before = far.read_with(cx, |w, _| w.visual_tab_ids());
        handle
            .update(cx, |v, window, cx| {
                v.visual_open_remote_shell(0, window, cx)
            })
            .unwrap();
        let mut opened = None;
        for _ in 0..60 {
            wait(250).await;
            let now = far.read_with(cx, |w, _| w.visual_tab_ids());
            opened = now.into_iter().find(|t| !before.contains(t));
            if opened.is_some() {
                break;
            }
        }
        let opened = opened.expect("「＋」 opened no tab there");
        let shown = handle.update(cx, |v, _, _| v.visual_hosts()).unwrap();
        assert!(shown.0.is_some(), "「＋」 did not draw that machine here");
        wait(1500).await;
        shoot("remote-open.png", cx);
        handle
            .update(cx, |_, _, cx| far.update(cx, |w, cx| w.visual_close_tab_id(&opened, cx)))
            .unwrap();
        // 「关闭终端」 in a peek of its session's terminal ends it there.
        let mut peeked = false;
        for _ in 0..40 {
            wait(250).await;
            peeked = handle
                .update(cx, |v, window, cx| v.visual_peek_remote(0, "far", window, cx))
                .unwrap();
            if peeked {
                break;
            }
        }
        assert!(peeked, "no peek of its terminal");
        wait(1000).await;
        handle
            .update(cx, |v, _, cx| v.visual_end_remote(cx))
            .unwrap();
        let mut ended = false;
        for _ in 0..60 {
            wait(250).await;
            let peek = handle.update(cx, |v, _, _| v.visual_peek_key()).unwrap();
            let open = far.read_with(cx, |w, _| w.visual_tab_ids()).contains(&"t".to_owned());
            ended = peek.is_none() && !open;
            if ended {
                break;
            }
        }
        assert!(ended, "「关闭终端」 left its terminal there");
        handle.update(cx, |v, _, cx| v.visual_open_ended_row(cx)).unwrap();
        shoot("remote-history-card.png", cx);
        eprintln!(
            "remote board PASS: card in 要你处理, kept in 做完了, 「＋」 opened a tab there, 「关闭终端」 ended one"
        );
        cx.update(|cx| cx.quit());
    })
    .detach();
    true
}
