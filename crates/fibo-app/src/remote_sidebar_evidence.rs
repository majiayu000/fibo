//! MOORING_REMOTE_SIDEBAR_EVIDENCE: the three layouts for other machines in the left
//! column (docs/multi-machine/spec.md). The outer script starts this machine's host and
//! another's, each with one Codex session to review, and a third machine that never
//! connects. Checks what each layout lists and that nothing right of the column changes
//! between them, follows the next-waiting key across machines, then stops the other machine and checks its
//! row stays, faded. Saves every step.
use super::*;
#[path = "remote_sidebar_selection.rs"]
mod selection;
#[path = "remote_unlinked_evidence.rs"]
mod unlinked;

/// Whether the pixels right of the column are as they were: a label that ticks meanwhile
/// (a pane's age going from 2分 to 3分 on a slow run) is a few hundred pixels; anything
/// laid out anew moves far more than a thousandth of them.
fn untouched(now: &[u8], before: &[u8]) -> bool {
    if now == before {
        return true;
    }
    let changed = (now.chunks(4).zip(before.chunks(4)))
        .filter(|(a, b)| a != b)
        .count();
    now.len() == before.len() && changed * 1000 <= now.len() / 4
}

pub(super) fn start(
    handle: WindowHandle<workbench::Workbench>,
    directory: PathBuf,
    cx: &mut App,
) -> bool {
    if std::env::var_os("MOORING_REAL_SELECTION_EVIDENCE").is_some() {
        return selection::real(handle, directory, cx);
    }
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
                {
                    // The window's pixels right of the column, which no layout may touch.
                    let left = 316 * window.scale_factor() as u32;
                    let mut right = Vec::new();
                    for y in 0..shot.height() {
                        for x in left..shot.width() {
                            right.extend_from_slice(&shot.get_pixel(x, y).0);
                        }
                    }
                    right
                }
            })
            .unwrap()
        };
        let column = |cx: &mut gpui::AsyncApp| {
            handle.update(cx, |v, _, cx| v.visual_column(cx)).unwrap()
        };
        if std::env::var_os("MOORING_UNLINKED_CLICK_EVIDENCE").is_some() {
            unlinked::opens(handle, cx).await;
            cx.update(|cx| cx.quit());
            return;
        }
        if std::env::var_os("MOORING_DELAYED_NAV_EVIDENCE").is_some() {
            handle.update(cx, |v, window, cx| {
                assert!(!v.visual_reached("me@far"), "fixture did not delay the SSH route");
                v.visual_show_host("me@far", Some("s"), window, cx);
                v.visual_show_local(window, cx);
            }).unwrap();
            let mut reached = false;
            for _ in 0..80 {
                reached = handle.update(cx, |v, _, _| v.visual_reached("me@far")).unwrap();
                if reached { break; }
                wait(250).await;
            }
            assert!(reached, "delayed host never connected");
            assert!(handle.update(cx, |v, _, _| v.visual_hosted().is_none()).unwrap(),
                "late route completion covered the local workspace");
            eprintln!("delayed navigation PASS: the remote host connected in the background");
            cx.update(|cx| cx.quit());
            return;
        }
        if std::env::var_os("MOORING_SEEN_VISIBILITY_EVIDENCE").is_some() {
            use fibo_core::protocol::{rpc, Reply, Request};
            use std::io::Write as _;
            for _ in 0..80 {
                if handle.update(cx, |v, _, _| v.visual_reached("me@far")).unwrap() {
                    break;
                }
                wait(250).await;
            }
            handle.update(cx, |v, window, cx| v.visual_show_host("me@far", Some("s"), window, cx)).unwrap();
            wait(400).await;
            let remote = handle.update(cx, |v, _, _| v.visual_hosted().unwrap().downgrade()).unwrap();
            shoot("remote-open.png", cx);

            let fixture = directory.parent().unwrap();
            let local = fixture.join("rt/workbench.sock");
            let read = || {
                let Reply::Workspace(w) = rpc(&local, &Request::Workspace).unwrap() else {
                    panic!("missing local workspace");
                };
                let session = w.agent_sessions.iter().find(|s| s.cli_session_id == "here-codex").unwrap();
                (w.current_turn(&session.id).map(str::to_owned), w.turn_seen(&session.id))
            };
            let first = read().0;
            let now = fibo_core::content::now();
            let mut transcript = std::fs::OpenOptions::new().append(true)
                .open(fixture.join("home/.codex/sessions/here-codex.jsonl")).unwrap();
            for (kind, payload) in [
                ("event_msg", serde_json::json!({"type":"user_message","message":"Finishes while away"})),
                ("event_msg", serde_json::json!({"type":"task_started","turn_id":"while-away"})),
                ("event_msg", serde_json::json!({"type":"task_complete","last_agent_message":"Ready to review"})),
            ] {
                writeln!(transcript, "{}", serde_json::json!({"timestamp":now,"type":kind,"payload":payload})).unwrap();
            }
            drop(transcript);
            for _ in 0..40 {
                if read().0 != first { break; }
                wait(200).await;
            }
            wait(1000).await;
            let (turn, hidden_seen) = read();
            assert_ne!(turn, first, "the local host did not finish a different turn");
            assert!(!hidden_seen, "the hidden local pane reported a turn as seen");
            let _ = remote.update(cx, |v, cx| v.visual_go_home(cx));
            for _ in 0..40 {
                if read().1 { break; }
                wait(200).await;
            }
            assert!(read().1, "returning to the local pane did not report the turn");
            shoot("local-return.png", cx);
            eprintln!("seen visibility PASS: hidden=false, returned=true");
            cx.update(|cx| cx.quit());
            return;
        }
        if std::env::var_os("MOORING_QUIET_RESUME_EVIDENCE").is_some() {
            assert!(handle.update(cx, |v, _, _| v.visual_machine_quiet(0)).unwrap());
            assert_eq!(column(cx).0, 0, "a saved quiet machine started listing before it was resumed");
            handle.update(cx, |v, _, cx| v.visual_set_machine_quiet(0, false, cx)).unwrap();
            // Reach requests run at the next draw, which an offscreen window may never get.
            shoot("quiet-resuming.png", cx);
            let online = |cx: &mut gpui::AsyncApp| handle.update(cx, |v, _, _| {
                v.visual_machine_rows("me@far").is_some_and(|r| r.0)
            }).unwrap();
            for _ in 0..80 {
                wait(250).await;
                if online(cx) && column(cx).0 == 1 {
                    break;
                }
            }
            assert!(online(cx), "resuming a quiet machine did not connect it");
            assert_eq!(column(cx).0, 1, "the resumed machine did not contribute its row");
            assert_eq!(handle.update(cx, |v, _, _| v.visual_wants()).unwrap(), 2);
            shoot("quiet-resume.png", cx);
            eprintln!("quiet resume PASS");
            cx.update(|cx| cx.quit());
            return;
        }
        if std::env::var_os("MOORING_QUIET_RESTART").is_some() {
            // The other machine is stopped by now, so what this can tell is the state read
            // back and its line; the counts were checked while it was up.
            let mut quiet = false;
            for _ in 0..40 {
                wait(250).await;
                quiet = handle.update(cx, |v, _, _| v.visual_machine_quiet(0)).unwrap();
                if quiet && handle.update(cx, |v, _, _| v.visual_wants()).unwrap() == 1 {
                    break;
                }
            }
            assert!(quiet, "先不管 was forgotten across a launch");
            assert_eq!(column(cx).0, 0, "a machine quiet since the last launch is listed");
            shoot("quiet-relaunch.png", cx);
            eprintln!("quiet relaunch PASS");
            cx.update(|cx| cx.quit());
            return;
        }
        let mut listed = 0;
        for _ in 0..160 {
            wait(250).await;
            listed = column(cx).0;
            if listed == 1 {
                break;
            }
        }
        assert_eq!(listed, 1, "the other machine's session never reached the list");
        let offered = handle
            .update(cx, |v, _, _| v.visual_sidebar_presets())
            .unwrap();
        assert!(
            offered.iter().any(|p| p == "machine-rail")
                && offered.iter().any(|p| p == "machine-fold"),
            "{offered:?}"
        );
        wait(800).await;

        // Both machines' waiting counts in the title row, which says the same in every layout.
        let wants = |cx: &mut gpui::AsyncApp| handle.update(cx, |v, _, _| v.visual_wants()).unwrap();
        assert_eq!(wants(cx), 2, "the title row counts this machine's and the other's");

        // A: every machine in one list; a chip shows one alone.
        assert_eq!(column(cx), (1, None, false), "A lists both machines");
        let base = shoot("a-mixed.png", cx);
        handle
            .update(cx, |v, _, cx| v.visual_scope_machine(Some(0), cx))
            .unwrap();
        wait(300).await;
        assert_eq!(column(cx), (1, Some(0), true), "A's chip shows one machine");
        let scoped = shoot("a-one-machine.png", cx);
        handle
            .update(cx, |v, _, cx| v.visual_scope_machine(None, cx))
            .unwrap();

        // B: the rail picks the machine the whole column shows.
        handle
            .update(cx, |v, _, cx| v.visual_choose_preset("machine-rail", cx))
            .unwrap();
        wait(300).await;
        assert_eq!(column(cx), (0, None, false), "B starts on this machine");
        let rail_here = shoot("b-this-machine.png", cx);
        handle
            .update(cx, |v, _, cx| v.visual_scope_machine(Some(0), cx))
            .unwrap();
        wait(300).await;
        assert_eq!(column(cx), (1, Some(0), true), "B shows that machine alone");
        let rail_far = shoot("b-other-machine.png", cx);
        handle
            .update(cx, |v, _, cx| v.visual_scope_machine(None, cx))
            .unwrap();

        // C: a section per machine, none of them mixed into this machine's list.
        handle
            .update(cx, |v, _, cx| v.visual_choose_preset("machine-fold", cx))
            .unwrap();
        wait(300).await;
        assert_eq!(column(cx), (0, None, false), "C keeps its sections apart");
        let sections = shoot("c-sections.png", cx);

        // Only the column changed.
        for (name, shot) in [
            ("A with a chip", &scoped),
            ("B on this machine", &rail_here),
            ("B on the other machine", &rail_far),
            ("C", &sections),
        ] {
            assert!(untouched(shot, &base), "{name} changed something right of the column");
        }

        // the next-waiting key goes across machines and the rail follows.
        handle
            .update(cx, |v, _, cx| v.visual_choose_preset("machine-rail", cx))
            .unwrap();
        let press = |cx: &mut gpui::AsyncApp| {
            handle
                .update(cx, |v, window, cx| v.visual_next_waiting(window, cx))
                .unwrap()
        };
        // The script configures the fixture before starting the app. A remote
        // selection must reach the same terminal in the requested presentation.
        let peek_on = std::env::var("MOORING_EVIDENCE_PEEK").as_deref() != Ok("off");
        let far_key = handle.update(cx, |v, _, a| v.visual_remote_row_key(0, "far", a)).unwrap();
        let destination = |cx: &mut gpui::AsyncApp| {
            handle.update(cx, |v, _, a| {
                let focused = v.visual_hosted().and_then(|h| h.read(a).visual_focused());
                (crate::ui::peek::enabled(a), v.visual_peek_key(), v.visual_hosts().0, focused)
            }).unwrap()
        };
        let far = if peek_on {
            (true, Some(far_key), None, None)
        } else {
            (false, None, Some("me@far".to_owned()), Some("far".to_owned()))
        };
        // This machine's session is the one in front, so the first goes across.
        press(cx);
        wait(1000).await;
        assert_eq!(column(cx).1, Some(0), "the first the next-waiting key goes to the other machine");
        assert_eq!(destination(cx), far, "the next-waiting key reaches the remote terminal");
        shoot("b-after-next.png", cx);
        press(cx);
        wait(500).await;
        assert_eq!(column(cx).1, None, "the next the next-waiting key comes back");
        assert_eq!(destination(cx), (peek_on, None, None, None), "the next jump returns home");
        // Each machine's space shown alone stays so when the row ⌘J lands on is in it, and
        // lists every space again when it is not; this machine's session is in `s`.
        let filters = |cx: &mut gpui::AsyncApp| {
            handle.update(cx, |v, _, _| (v.visual_stored_space_filter(), v.visual_machine_space_filter())).unwrap()
        };
        for (space, kept) in [("empty", None), ("s", Some("s"))] {
            press(cx);
            wait(1000).await;
            assert_eq!(column(cx).1, Some(0), "the next-waiting key did not go across again");
            assert_eq!(destination(cx), far);
            let narrow = |cx: &mut gpui::AsyncApp| {
                handle.update(cx, |v, _, cx| v.visual_narrow_to_space(space, cx)).unwrap();
            };
            narrow(cx);
            if !peek_on {
                // A local chip replaces an embedded remote workbench. From the
                // local terminal in s, the next jump goes OUT, not back. The two
                // machines deliberately have the same space id.
                assert_eq!(destination(cx), (false, None, None, None));
                assert_eq!(filters(cx), (Some(space.to_owned()), None));
                if space == "s" {
                    press(cx);
                    wait(1000).await;
                    assert_eq!(destination(cx), far);
                    assert_eq!(filters(cx), (None, None));
                    narrow(cx);
                }
                // Re-establish the remote starting point for the return journey.
                handle.update(cx, |v, w, a| v.visual_click_remote_row(0, "far", w, a)).unwrap();
                wait(500).await;
            }
            assert_eq!(destination(cx), far);
            assert_eq!(filters(cx), (Some(space.to_owned()), None));
            press(cx);
            wait(500).await;
            assert_eq!(destination(cx), (peek_on, None, None, None));
            assert_eq!(filters(cx), (kept.map(str::to_owned), None), "returning from far with local {space} selected");
        }
        handle
            .update(cx, |v, _, cx| v.visual_narrow_to_space("s", cx))
            .unwrap();

        // The other machine's rows are its sessions, listed from its workbench.
        let listed = handle
            .update(cx, |v, _, cx| v.visual_machine_sessions(0, cx))
            .unwrap();
        assert!(!listed.is_empty(), "the other machine listed no session from its workbench");
        // A click on the other machine's row opens it here.
        handle.update(cx, |v, _, cx| v.visual_close_peek(cx)).unwrap();
        handle
            .update(cx, |v, window, cx| v.visual_click_remote_row(0, "far", window, cx))
            .unwrap();
        wait(800).await;
        assert_eq!(destination(cx), far, "clicking a remote row reaches its terminal");
        eprintln!("remote destination PASS {far:?}");
        handle.update(cx, |v, w, a| {
            if peek_on { v.visual_close_peek(a) } else { v.visual_show_home(w, a) }
        }).unwrap();
        selection::one_row_lit(handle, cx).await;
        // The other machine's session row offers what this machine's rows do, done by its
        // host: 标记完成 there, then 撤销结局. Even with peek on, close can show confirmation.
        let menu = handle
            .update(cx, |v, _, cx| v.visual_remote_menu(0, "far", cx))
            .unwrap();
        for want in [t!("打开"), t!("置顶"), t!("重命名"), t!("标记完成"), t!("放弃")] {
            assert!(menu.contains(&want), "the other machine's row offers no {want}: {menu:?}");
        }
        assert!(menu.contains(&t!("关闭终端")), "missing close on a live session: {menu:?}");
        let settle = async |name: &str, want: &str, cx: &mut gpui::AsyncApp| {
            let done = handle
                .update(cx, |v, window, cx| v.visual_remote_menu_do(0, "far", name, window, cx))
                .unwrap();
            assert!(done, "the other machine's row offers no {name}");
            for _ in 0..40 {
                wait(250).await;
                let now = handle.update(cx, |v, _, _| v.visual_remote_outcome(0, "far")).unwrap();
                if now.as_deref() == Some(want) {
                    return;
                }
            }
            panic!("{name} on the other machine's row did not reach its host");
        };
        settle(t!("标记完成"), "done", cx).await;
        settle(t!("撤销结局"), "open", cx).await;

        handle.update(cx, |v, _, cx| v.visual_choose_preset("directory", cx)).unwrap();
        shoot("directory-shared.png", cx);

        // The column's motion, each moment held still and looked at. It moves nothing right
        // of the column, and once it ends the column is what it was and nothing is asked.
        handle
            .update(cx, |v, _, cx| v.visual_choose_preset("machine-fold", cx))
            .unwrap();
        wait(800).await;
        let hold = |ms: Option<u64>, cx: &mut gpui::AsyncApp| {
            handle.update(cx, |v, _, _| v.visual_hold_motion(ms)).unwrap();
        };
        let moving = |cx: &mut gpui::AsyncApp| {
            handle.update(cx, |v, _, _| v.visual_motion_moving()).unwrap()
        };
        let ask = |cx: &mut gpui::AsyncApp| {
            handle.update(cx, |v, _, cx| v.visual_motion_frame(cx)).unwrap();
        };
        let local = "machine:local";
        hold(Some(0), cx);
        let rest = shoot("motion-rest.png", cx);
        handle.update(cx, |v, _, cx| v.visual_toggle_group(local, cx)).unwrap();
        for (ms, name) in [(40, "close-40"), (90, "close-90")] {
            hold(Some(ms), cx);
            ask(cx);
            let shot = shoot(&format!("motion-{name}.png"), cx);
            assert!(moving(cx), "{name} should still be moving");
            assert!(untouched(&shot, &rest), "{name} moved something right of the column");
        }
        hold(Some(1000), cx);
        ask(cx);
        let shut = shoot("motion-closed.png", cx);
        assert!(!moving(cx), "closing never ended");
        assert!(untouched(&shut, &rest), "closed moved something right of the column");
        handle.update(cx, |v, _, cx| v.visual_toggle_group(local, cx)).unwrap();
        for (ms, name) in [(1060, "open-60"), (1110, "open-110"), (1170, "open-170")] {
            hold(Some(ms), cx);
            ask(cx);
            let shot = shoot(&format!("motion-{name}.png"), cx);
            assert!(moving(cx), "{name} should still be moving");
            assert!(untouched(&shot, &rest), "{name} moved something right of the column");
        }
        // A section moves as one block: done with its one row, not at the longest stagger.
        hold(Some(1200), cx);
        ask(cx);
        shoot("motion-open-200.png", cx);
        assert!(!moving(cx), "the section kept asking for frames after it had opened");
        hold(Some(3000), cx);
        ask(cx);
        shoot("motion-opened.png", cx);
        assert!(!moving(cx), "opening never ended");
        // Compared with the same view drawn before any of it, the whole window included.
        let whole = |name: &str| {
            let read = |n: &str| std::fs::read(directory.join(n)).unwrap();
            read(name) == read("motion-rest.png")
        };
        assert!(whole("motion-opened.png"), "the column did not come back to rest as it was");

        handle
            .update(cx, |v, _, cx| v.visual_choose_preset("machine-rail", cx))
            .unwrap();
        hold(Some(10_000), cx);
        ask(cx);
        let rail = shoot("motion-rail-rest.png", cx);
        handle.update(cx, |v, _, cx| v.visual_scope_machine(Some(0), cx)).unwrap();
        for (ms, name) in [(10_060, "rail-60"), (10_130, "rail-130"), (10_210, "rail-210")] {
            hold(Some(ms), cx);
            ask(cx);
            let shot = shoot(&format!("motion-{name}.png"), cx);
            assert!(untouched(&shot, &rail), "{name} moved something right of the column");
        }
        hold(Some(11_000), cx);
        ask(cx);
        shoot("motion-rail-end.png", cx);
        assert!(!moving(cx), "the rail's motion never ended");
        // The machine's spaces narrow the list: the empty one to nothing, its own to its row.
        let ids = handle.update(cx, |v, _, _| v.visual_machine_space_ids(0)).unwrap();
        assert_eq!(ids.len(), 2, "the other machine has two spaces: {ids:?}");
        let empty = ids.iter().find(|i| *i == "empty").unwrap().clone();
        let own = ids.iter().find(|i| *i != "empty").unwrap().clone();
        let settle = |at, cx: &mut gpui::AsyncApp| {
            hold(Some(at), cx);
            ask(cx);
        };
        handle.update(cx, |v, _, cx| v.visual_machine_space(0, &empty, cx)).unwrap();
        settle(13_000, cx);
        shoot("space-empty.png", cx);
        assert_eq!(column(cx).0, 0, "the empty space still lists the row");
        handle.update(cx, |v, _, cx| v.visual_machine_space(0, &own, cx)).unwrap();
        settle(14_000, cx);
        let on_own = shoot("space-own.png", cx);
        assert_eq!(column(cx).0, 1, "its own space lost the row");
        assert!(untouched(&on_own, &rail), "a machine's space moved something right of the column");
        handle.update(cx, |v, _, cx| v.visual_machine_space(0, &own, cx)).unwrap();
        settle(15_000, cx);
        assert_eq!(column(cx).0, 1, "all spaces again");
        // Going to another machine forgets it.
        handle.update(cx, |v, _, cx| v.visual_machine_space(0, &empty, cx)).unwrap();
        handle.update(cx, |v, _, cx| v.visual_scope_machine(None, cx)).unwrap();
        settle(16_000, cx);
        handle.update(cx, |v, _, cx| v.visual_scope_machine(Some(0), cx)).unwrap();
        settle(17_000, cx);
        assert_eq!(column(cx).0, 1, "the space stayed picked after leaving the machine");
        handle.update(cx, |v, _, cx| v.visual_scope_machine(None, cx)).unwrap();
        settle(18_000, cx);
        hold(None, cx);

        // The rail's foot opens the page where computers are added.
        handle.update(cx, |v, w, cx| v.visual_rail_add(w, cx)).unwrap();
        let page = handle.update(cx, |v, _, cx| v.visual_settings_page_name(cx)).unwrap();
        assert_eq!(page, "手机与远程", "the rail's + opened another page");
        handle.update(cx, |v, _, cx| v.visual_settings_close(cx)).unwrap();
        wait(200).await;


        // 按机器: a machine reads like this one, its spaces under its heading, and a new one
        // can be made there. All of it through that machine's real host.
        handle
            .update(cx, |v, _, cx| v.visual_choose_preset("machine-fold", cx))
            .unwrap();
        wait(300).await;
        shoot("spaces-fold.png", cx);
        assert!(
            handle.update(cx, |v, _, _| v.visual_machine_adds_spaces(0)).unwrap(),
            "a current host offers no new space"
        );
        handle.update(cx, |v, _, cx| v.visual_add_space("other", "", cx)).unwrap();
        wait(300).await;
        handle.update(cx, |v, _, cx| v.visual_set_space_quiet("other", true, cx)).unwrap();
        wait(900).await;
        shoot("spaces-put-aside.png", cx);
        let ids = |cx: &mut gpui::AsyncApp| {
            handle.update(cx, |v, _, _| v.visual_machine_space_ids(0)).unwrap()
        };
        let editing = |cx: &mut gpui::AsyncApp| {
            handle.update(cx, |v, window, cx| v.visual_space_state(window, cx).1).unwrap()
        };
        let before = ids(cx).len();
        handle.update(cx, |v, w, cx| v.visual_begin_add_machine_space(0, w, cx)).unwrap();
        for _ in 0..50 {
            wait(100).await;
            // The hidden fixture has no guaranteed display tick. The field
            // is focused when the new row is drawn after the host reply.
            cx.update_window(handle.into(), |_, window, app| {
                window.refresh();
                window.draw(app).clear(app);
            }).unwrap();
            if editing(cx).is_some() { break; }
        }
        assert_eq!(editing(cx), Some(("新空间".into(), true)));
        assert_eq!(ids(cx).len(), before + 1, "the plus waited for a name");
        shoot("spaces-panel.png", cx);
        let chosen = handle.update(cx, |v, _, _| v.visual_machine_space_filter()).unwrap();
        handle.update(cx, |v, _, cx| {
            v.visual_space_rename_type("", cx);
            v.visual_end_space_rename(true, cx);
        }).unwrap();
        wait(200).await;
        assert!(editing(cx).is_none());
        let id = chosen.as_deref().unwrap();
        assert_eq!(handle.update(cx, |v, _, _| v.visual_machine_space_named(0, id)).unwrap(),
            Some(("新空间".to_owned(), String::new())), "an empty edit lost the default name");
        handle.update(cx, |v, w, cx| {
            let host = v.visual_hosts().0.unwrap();
            v.visual_space_menu_on(Some(&host), id, cx);
            v.visual_menu_rename_space(w, cx);
            v.visual_space_rename_type("我的新空间", cx);
            v.visual_end_space_rename(true, cx);
        }).unwrap();
        wait(2500).await;
        let after = ids(cx);
        assert_eq!(after.len(), before + 1, "its host's list has no new space: {after:?}");
        assert!(
            chosen.as_ref().is_some_and(|c| after.contains(c)),
            "the new space was not chosen"
        );
        let made = handle
            .update(cx, |v, _, _| v.visual_machine_space_named(0, chosen.as_deref().unwrap()))
            .unwrap();
        assert_eq!(
            made,
            Some(("我的新空间".to_owned(), String::new())),
            "made under another name, or a folder was looked up"
        );
        shoot("spaces-made.png", cx);
        handle.update(cx, |v, _, cx| v.visual_machine_space(0, chosen.as_deref().unwrap(), cx)).unwrap();
        handle.update(cx, |v, w, cx| v.visual_show_local(w, cx)).unwrap();
        handle.update(cx, |v, _, cx| v.visual_set_space_quiet("other", false, cx)).unwrap();
        wait(900).await;
        eprintln!("machine spaces PASS: plus, inline name, blank keeps default, menu rename");

        // 先不管这台: out of every count, the key and the board, in every layout; looking at
        // its sessions does not end it, and the words and the file follow both ways.
        handle
            .update(cx, |v, _, cx| v.visual_choose_preset("recent", cx))
            .unwrap();
        wait(300).await;
        let file = std::path::PathBuf::from(std::env::var("HOME").unwrap())
            .join(".config/fibo/machines.json");
        let saved = || std::fs::read_to_string(&file).unwrap().contains("\"quiet\": true");
        assert!(!saved(), "a machine started out quiet");
        assert_eq!(wants(cx), 2, "both machines before 先不管");
        handle
            .update(cx, |v, _, cx| v.visual_scope_machine(Some(0), cx))
            .unwrap();
        wait(300).await;
        handle
            .update(cx, |v, _, cx| v.visual_machine_menu(0, true, cx))
            .unwrap();
        wait(200).await;
        shoot("quiet-menu.png", cx);
        handle
            .update(cx, |v, _, cx| v.visual_set_machine_quiet(0, true, cx))
            .unwrap();
        wait(300).await;
        assert!(saved(), "先不管 was not saved");
        assert_eq!(column(cx), (0, None, false), "先不管 left the column on that machine");
        assert_eq!(wants(cx), 1, "a quiet machine counts in the title row");
        assert_eq!(
            handle.update(cx, |v, _, _| v.visual_quiet_waiting(0)).unwrap(),
            1,
            "its line lost count of what waits"
        );
        assert!(
            handle.update(cx, |v, _, a| v.visual_remote_columns(a)).unwrap().iter().all(|(id, _)| id != "far"),
            "a quiet machine's card stayed on the board"
        );
        shoot("quiet-a.png", cx);
        handle
            .update(cx, |v, _, cx| v.visual_scope_machine(Some(0), cx))
            .unwrap();
        assert_eq!(column(cx).1, None, "a quiet machine can be shown alone");
        handle
            .update(cx, |v, _, cx| v.visual_scope_machine(None, cx))
            .unwrap();
        for (preset, shot) in [("machine-rail", "quiet-b.png"), ("machine-fold", "quiet-c.png")] {
            handle
                .update(cx, |v, _, cx| v.visual_choose_preset(preset, cx))
                .unwrap();
            wait(300).await;
            assert_eq!(column(cx).0, 0, "{preset} lists a quiet machine");
            assert_eq!(wants(cx), 1, "{preset} counts a quiet machine");
            shoot(shot, cx);
        }
        // The pointer over the gray line's 接着管, then away again.
        for (at, shot) in [((279., 793.), "quiet-c-hover.png"), ((150., 100.), "quiet-c-left.png")] {
            cx.update_window(handle.into(), |_, w, a| {
                let position = gpui::point(px(at.0), px(at.1));
                let pointer = gpui::MouseMoveEvent { position, pressed_button: None, modifiers: Default::default() };
                w.dispatch_event(gpui::InputEvent::to_platform_input(pointer), a);
            })
            .unwrap();
            wait(100).await;
            shoot(shot, cx);
        }
        handle
            .update(cx, |v, _, cx| v.visual_choose_preset("recent", cx))
            .unwrap();
        handle
            .update(cx, |v, _, cx| v.visual_quiet_unfold(0, true, cx))
            .unwrap();
        wait(300).await;
        shoot("quiet-open.png", cx);
        let opened = handle
            .update(cx, |v, w, cx| v.visual_peek_remote(0, "far", w, cx))
            .unwrap();
        assert!(opened, "a quiet machine's session did not open");
        wait(500).await;
        shoot("quiet-peek.png", cx);
        assert_eq!(wants(cx), 1, "looking at a quiet machine ended 先不管");
        assert!(saved(), "looking at a quiet machine ended 先不管");
        // A mouse report is not work; a key is: it comes back at once, the peek stays open.
        handle.update(cx, |v, _, cx| v.visual_in_peek("\u{1b}[<0;1;1M", true, cx)).unwrap();
        wait(300).await;
        assert!(saved(), "a mouse report brought a quiet machine back");
        handle.update(cx, |v, _, cx| v.visual_in_peek("x", false, cx)).unwrap();
        wait(300).await;
        assert!(!saved(), "typing did not bring a quiet machine back");
        assert_eq!(wants(cx), 2, "typing did not bring its count back");
        assert!(
            handle.update(cx, |v, _, _| v.visual_peek_key()).unwrap().is_some(),
            "coming back closed the peek you were typing in"
        );
        shoot("quiet-typed.png", cx);
        handle.update(cx, |v, _, cx| v.visual_set_machine_quiet(0, true, cx)).unwrap();
        wait(900).await;
        assert!(saved(), "put aside again was not saved");
        handle.update(cx, |v, _, cx| v.visual_close_peek(cx)).unwrap();
        handle.update(cx, |v, _, cx| v.visual_show_board(cx)).unwrap();
        wait(400).await;
        shoot("quiet-board.png", cx);
        handle.update(cx, |v, _, cx| v.visual_leave_board(cx)).unwrap();
        wait(200).await;
        // Back by ⌘P's words, then away by them.
        let back = handle
            .update(cx, |v, _, cx| v.visual_machine_hit("接着管", cx))
            .unwrap();
        wait(300).await;
        assert_eq!(back.as_deref(), Some("接着管 far"));
        assert!(!saved(), "接着管 was not saved");
        assert_eq!(wants(cx), 2, "接着管 did not bring its count back");
        assert_eq!(column(cx).0, 1, "接着管 did not bring its row back");
        shoot("resumed-a.png", cx);
        // The flight: where it went has to be seen. Held at each moment, then it must end.
        let held = |ms: u64, name: &str, cx: &mut gpui::AsyncApp| {
            handle.update(cx, |v, _, _| v.visual_hold_motion(Some(ms))).unwrap();
            handle.update(cx, |_, _, cx| cx.notify()).unwrap();
            shoot(name, cx);
            handle.update(cx, |v, _, _| v.visual_quiet_moving()).unwrap()
        };
        let marks = |cx: &mut gpui::AsyncApp| {
            handle.update(cx, |v, _, _| v.visual_flight_marks(0)).unwrap()
        };
        let over = |a: Option<(f32, f32)>, b: Option<(f32, f32)>, what: &str| {
            let (a, b) = (a.expect(what), b.expect(what));
            assert!(
                (a.0 - b.0).abs() <= 1. && (a.1 - b.1).abs() <= 1.,
                "{what}: {a:?} against {b:?}"
            );
        };
        // At each end the square in flight lies on the real one, in every layout.
        let mut at = 0;
        for (preset, tag) in [("machine-fold", "c"), ("recent", "a"), ("machine-rail", "b")] {
            handle.update(cx, |v, _, _| v.visual_hold_motion(Some(at))).unwrap();
            handle
                .update(cx, |v, _, cx| v.visual_choose_preset(preset, cx))
                .unwrap();
            at += 2000;
            assert!(!held(at, &format!("fly-{tag}-before.png"), cx), "{preset} kept moving");
            handle
                .update(cx, |v, _, cx| v.visual_set_machine_quiet(0, true, cx))
                .unwrap();
            assert!(held(at + 1, &format!("fly-{tag}-000.png"), cx));
            let [heading, _, flying] = marks(cx);
            over(flying, heading, "the flight did not start on the machine's own square");
            for ms in [60, 150, 260, 390] {
                assert!(held(at + ms, &format!("fly-{tag}-{ms}.png"), cx));
            }
            assert!(held(at + 419, &format!("fly-{tag}-419.png"), cx));
            let [_, line, flying] = marks(cx);
            over(flying, line, "the flight did not land on the line's square");
            assert!(held(at + 560, &format!("fly-{tag}-glow.png"), cx));
            assert!(!held(at + 1100, &format!("fly-{tag}-rest.png"), cx), "the flight never ended");
            at += 1100;
            handle.update(cx, |v, _, _| v.visual_hold_motion(Some(at))).unwrap();
            handle
                .update(cx, |v, _, cx| v.visual_set_machine_quiet(0, false, cx))
                .unwrap();
            assert!(held(at + 1, &format!("back-{tag}-000.png"), cx));
            let [_, line, flying] = marks(cx);
            over(flying, line, "going back did not start on the line's square");
            assert!(held(at + 200, &format!("back-{tag}-200.png"), cx));
            assert!(held(at + 419, &format!("back-{tag}-419.png"), cx));
            let [heading, _, flying] = marks(cx);
            over(flying, heading, "going back did not land on the machine's own square");
            assert!(!held(at + 900, &format!("back-{tag}-rest.png"), cx), "the way back never ended");
            at += 900;
        }
        handle.update(cx, |v, _, _| v.visual_hold_motion(None)).unwrap();
        handle
            .update(cx, |v, _, cx| v.visual_choose_preset("recent", cx))
            .unwrap();
        wait(400).await;
        let away = handle
            .update(cx, |v, _, cx| v.visual_machine_hit("先不管", cx))
            .unwrap();
        assert_eq!(away.as_deref(), Some("先不管 far"));
        wait(300).await;
        // ⌘J stays on this machine with nothing else waiting there.
        handle.update(cx, |v, w, cx| v.visual_next_waiting(w, cx)).unwrap();
        wait(300).await;
        let peek = handle.update(cx, |v, _, _| v.visual_peek_key()).unwrap();
        assert!(
            !peek.is_some_and(|k| k.starts_with("remote:")),
            "the next-waiting key went to a quiet machine"
        );

        // The other machine drops off: its row stays, faded, and it counts as down.
        handle
            .update(cx, |v, _, cx| v.visual_choose_preset("recent", cx))
            .unwrap();
        let far = std::env::var("MOORING_FAR_PID").expect("MOORING_FAR_PID");
        std::process::Command::new("kill").arg(&far).status().unwrap();
        let mut down = false;
        for _ in 0..80 {
            wait(250).await;
            down = handle
                .update(cx, |v, _, _| v.visual_machine_online(0))
                .unwrap()
                == Some(false);
            if down {
                break;
            }
        }
        assert!(down, "the stopped machine still reads as connected");
        // Quiet through the drop: nothing moves, and it still counts what it listed last.
        assert_eq!(wants(cx), 1, "a drop moved a quiet machine's count");
        assert_eq!(
            handle.update(cx, |v, _, _| v.visual_quiet_waiting(0)).unwrap(),
            1,
            "a drop changed a quiet machine's line"
        );
        wait(300).await;
        shoot("quiet-dropped.png", cx);
        // Back while it is down: it reads as any machine that dropped off.
        handle
            .update(cx, |v, _, cx| v.visual_set_machine_quiet(0, false, cx))
            .unwrap();
        wait(300).await;
        assert!(!saved(), "接着管 while down was not saved");
        assert_eq!(wants(cx), 1, "a machine that dropped off still counts in the title row");
        assert_eq!(column(cx).0, 1, "its last row left the list");
        shoot("a-dropped.png", cx);
        handle
            .update(cx, |v, _, cx| v.visual_choose_preset("machine-fold", cx))
            .unwrap();
        wait(300).await;
        shoot("c-dropped.png", cx);
        // Left quiet for the next launch, which the outer script makes.
        handle
            .update(cx, |v, _, cx| v.visual_set_machine_quiet(0, true, cx))
            .unwrap();
        wait(200).await;
        assert!(saved(), "the last 先不管 was not saved");
        eprintln!("remote sidebar PASS: A, B, C listed as they should, right of the column unchanged, the next-waiting key crossed machines, dropped machine kept and faded");
        cx.update(|cx| cx.quit());
    })
    .detach();
    true
}
