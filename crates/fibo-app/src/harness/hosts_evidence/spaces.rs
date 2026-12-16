//! Run the same sidebar operations against two isolated hosts. The other
//! workspace holds the same id so a write to the wrong place is observable.
use super::*;

pub(super) async fn check(
    handle: WindowHandle<workbench::Workbench>,
    far: &gpui::Entity<workbench::Workbench>,
    alias: &str,
    shoot: &impl Fn(&str, &mut gpui::AsyncApp),
    cx: &mut gpui::AsyncApp,
) {
    let executor = cx.background_executor().clone();
    macro_rules! until {
        ($condition:expr) => {{
            let mut found = false;
            for _ in 0..60 {
                executor.timer(Duration::from_millis(100)).await;
                if $condition {
                    found = true;
                    break;
                }
            }
            assert!(found, "timed out waiting for {}", stringify!($condition));
        }};
    }
    for (machine, other, prefix) in [(None, Some(alias), "local"), (Some(alias), None, "remote")] {
        let id = handle
            .update(cx, |v, window, cx| {
                v.visual_show_board(cx);
                if machine.is_some() {
                    far.update(cx, |w, cx| w.visual_show_board(cx));
                    v.visual_begin_add_machine_space(0, window, cx);
                } else {
                    v.visual_new_space(window, cx);
                }
                assert_eq!(v.visual_hosts().0.as_deref(), machine);
                let owner = if machine.is_some() { far.read(cx) } else { &*v };
                assert!(!owner.visual_board_and_wants().0);
                assert!(owner.visual_shown_tab().is_none());
                owner.visual_looking_at().0
            })
            .unwrap();
        let details = |host: Option<&str>, cx: &mut gpui::AsyncApp| {
            handle
                .update(cx, |v, _, cx| v.visual_space_details(host, &id, cx))
                .unwrap()
        };
        let editing = |cx: &mut gpui::AsyncApp| {
            handle
                .update(cx, |v, w, cx| v.visual_space_state(w, cx).1)
                .unwrap()
        };
        until!(details(machine, cx).is_some());
        shoot(&format!("spaces-{prefix}-plus.png"), cx);
        assert_eq!(editing(cx), Some(("新空间".into(), true)), "{prefix}");
        let agents = |cx: &mut gpui::AsyncApp| {
            handle
                .update(cx, |v, _, cx| {
                    let owner = if machine.is_some() { far.read(cx) } else { &*v };
                    owner.visual_agents_found()
                })
                .unwrap()
        };
        until!(agents(cx).is_some());
        assert_eq!(
            agents(cx),
            Some((machine.is_none(), machine.is_some())),
            "wrong login shell on {prefix}"
        );
        shoot(&format!("spaces-{prefix}-agents.png"), cx);
        let default = details(machine, cx).unwrap();
        assert_eq!(default, ("新空间".into(), String::new(), false));
        assert!(details(other, cx).is_none());
        // Esc cancels only the name. The new space remains selected and usable.
        handle
            .update(cx, |v, _, cx| {
                v.visual_space_rename_type("discard this", cx);
                v.visual_end_space_rename(false, cx);
            })
            .unwrap();
        until!(editing(cx).is_none());
        assert_eq!(details(machine, cx), Some(default));
        // Menu shortcuts enter through the window even for a modal on far.
        handle
            .update(cx, |v, w, cx| {
                if machine.is_some() {
                    far.update(cx, |owner, cx| owner.show_worktree_form(w, cx));
                } else {
                    v.show_worktree_form(w, cx);
                }
                v.visual_sidebar_search(w, cx);
                let owner = if machine.is_some() { far.read(cx) } else { &*v };
                assert!(
                    !owner.visual_search_open(),
                    "sidebar search covered the modal on {prefix}"
                );
                assert!(v.visual_shortcut("search", w, cx));
                let owner = if machine.is_some() { far.read(cx) } else { &*v };
                assert!(
                    !owner.visual_search_open(),
                    "search covered the worktree name on {prefix}"
                );
                assert!(owner.visual_worktree_focused(w, cx));
                assert!(v.visual_shortcut("close", w, cx));
                let owner = if machine.is_some() { far.read(cx) } else { &*v };
                assert!(owner.visual_worktree_name(cx).is_none());
            })
            .unwrap();
        handle
            .update(cx, |v, _, cx| {
                if other.is_some() {
                    far.update(cx, |w, cx| w.visual_add_space(&id, "", cx));
                } else {
                    v.visual_add_space(&id, "", cx);
                }
            })
            .unwrap();
        until!(details(other, cx).is_some());
        let untouched = details(other, cx).unwrap();
        handle
            .update(cx, |v, _, cx| v.visual_space_menu_on(machine, &id, cx))
            .unwrap();
        shoot(&format!("spaces-{prefix}-menu.png"), cx);
        handle
            .update(cx, |v, w, cx| {
                v.visual_menu_rename_space(w, cx);
                v.visual_space_rename_type("  project  ", cx);
                v.visual_end_space_rename(true, cx);
            })
            .unwrap();
        until!(details(machine, cx).is_some_and(|s| s.0 == "project"));
        assert_eq!(details(other, cx).as_ref(), Some(&untouched));
        if machine.is_some() {
            // Resolve this path on far even with a local main area on screen.
            handle
                .update(cx, |v, w, cx| {
                    v.visual_show_local(w, cx);
                    v.visual_space_menu_on(machine, &id, cx);
                    v.visual_menu_choose_folder(w, cx);
                    v.visual_type_remote_folder(&id, "~/code/api", w, cx);
                })
                .unwrap();
            let expected = format!(
                "{}/code/api",
                std::env::var("MOORING_HOSTS_FARHOME").unwrap()
            );
            until!(
                handle
                    .update(cx, |v, _, _| v
                        .visual_remote_folder()
                        .is_some_and(|(paths, _, _)| paths.first() == Some(&expected)))
                    .unwrap()
            );
            shoot("spaces-remote-folder.png", cx);
            handle
                .update(cx, |v, _, cx| v.visual_choose_remote_folder(false, cx))
                .unwrap();
            until!(details(machine, cx).is_some_and(|s| s.1 == expected));
            assert_eq!(details(other, cx).as_ref(), Some(&untouched));
        }
        for quiet in [true, false] {
            handle
                .update(cx, |v, _, cx| {
                    v.visual_space_menu_on(machine, &id, cx);
                    v.visual_menu_quiet_space(cx);
                })
                .unwrap();
            until!(details(machine, cx).is_some_and(|s| s.2 == quiet));
            if quiet {
                shoot(&format!("spaces-{prefix}-aside.png"), cx);
            }
            assert_eq!(details(other, cx).as_ref(), Some(&untouched));
        }
        handle
            .update(cx, |v, window, cx| {
                let click =
                    |v: &mut workbench::Workbench,
                     window: &mut gpui::Window,
                     cx: &mut gpui::Context<workbench::Workbench>| {
                        if let Some(host) = machine {
                            v.visual_pick_machine_space(host, &id, window, cx);
                        } else {
                            v.visual_narrow_to_space(&id, cx);
                        }
                    };
                crate::ui::peek::choose(true, cx).unwrap();
                v.visual_show_board(cx);
                let back = v.visual_looking_at().0;
                for selected in [true, false] {
                    click(v, window, cx);
                    let (board, _, filter, _) = v.visual_overview_state(window, cx);
                    assert!(
                        board && v.visual_hosts().0.is_none(),
                        "filter left the board"
                    );
                    assert_eq!(filter.as_ref(), selected.then_some(&id));
                    assert_eq!(v.visual_looking_at().0, back);
                }
                v.visual_leave_board(cx);
                for selected in [true, false] {
                    click(v, window, cx);
                    assert_eq!(v.visual_hosts().0.as_deref(), machine);
                    let owner = if machine.is_some() { far.read(cx) } else { &*v };
                    assert_eq!(owner.visual_looking_at().0, id);
                    let filter = v
                        .visual_stored_space_filter()
                        .or_else(|| v.visual_machine_space_filter());
                    assert_eq!(filter.as_ref(), selected.then_some(&id));
                }
            })
            .unwrap();
        // Confirmation on one machine never counts as confirmation on the other.
        for host in [machine, other] {
            handle
                .update(cx, |v, _, cx| {
                    v.visual_space_menu_on(host, &id, cx);
                    v.visual_menu_remove_space(cx);
                    assert!(v.visual_space_menu_open());
                })
                .unwrap();
            assert!(details(host, cx).is_some());
        }
        for host in [machine, other] {
            handle
                .update(cx, |v, _, cx| {
                    v.visual_space_menu_on(host, &id, cx);
                    v.visual_menu_remove_space(cx);
                    assert!(v.visual_space_menu_open());
                    v.visual_menu_remove_space(cx);
                    assert!(!v.visual_space_menu_open());
                })
                .unwrap();
            until!(details(host, cx).is_none());
            if host == machine {
                assert_eq!(details(other, cx).as_ref(), Some(&untouched));
            }
        }
        handle
            .update(cx, |v, w, cx| {
                crate::ui::peek::choose(false, cx).unwrap();
                v.visual_show_local(w, cx);
            })
            .unwrap();
        eprintln!(
            "spaces {prefix} PASS: board, plus, agent availability, cancel, rename, same-id owner, quiet, resume, peek, remove"
        );
    }
}
