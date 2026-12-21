use super::*;

// #600: use the empty tab, then the tab strip and ⌘P while another pane is live.
// The repository is made here under the scene's HOME.
pub(super) fn start(
    handle: Option<WindowHandle<workbench::Workbench>>,
    evidence: Option<PathBuf>,
    cx: &mut App,
) -> bool {
    let (Some(handle), Some(directory)) = (handle, evidence) else {
        return false;
    };
    if std::env::var_os("MOORING_WORKTREE_EVIDENCE").is_none() {
        return false;
    }
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let repo = home.join("code/app");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "git {args:?}: {out:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README"), "app\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    git(&["branch", "release/one"]);
    std::fs::write(repo.join("main-only"), "main").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "second"]);
    git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
    ]);
    let repo = std::fs::canonicalize(&repo).unwrap();
    cx.spawn(async move |cx| {
        let executor = cx.background_executor().clone();
        let wait = move |s: u64| executor.timer(Duration::from_millis(s));
        wait(2000).await;
        std::fs::create_dir_all(&directory).unwrap();
        let shot = |name: &str, cx: &mut gpui::AsyncApp| {
            cx.update_window(handle.into(), |_, w, a| {
                w.refresh();
                w.draw(a).clear(a);
                w.render_to_image()
                    .unwrap()
                    .save(directory.join(format!("{name}.png")))
                    .unwrap();
            })
            .unwrap();
        };
        let dir = repo.to_string_lossy().into_owned();
        handle
            .update(cx, |v, _, cx| v.visual_add_space("app", &dir, cx))
            .unwrap();
        wait(800).await;
        handle
            .update(cx, |v, _, cx| v.visual_pick_space("app", cx))
            .unwrap();
        // A fresh install opens on the welcome page; the empty tab is behind it.
        handle
            .update(cx, |v, _, cx| v.visual_close_first_run(cx))
            .unwrap();
        // The branch is read in the background before the switch shows.
        let mut offered = false;
        for _ in 0..20 {
            wait(250).await;
            offered = handle
                .update(cx, |v, _, a| v.visual_worktree_offered(a))
                .unwrap();
            if offered {
                break;
            }
        }
        shot("0-switch-off", cx);
        assert!(offered, "a space in a git repository offers the switch");
        handle
            .update(cx, |v, _, cx| v.visual_worktree_toggle(cx))
            .unwrap();
        wait(300).await;
        shot("1-switch-on", cx);
        let mut made = Vec::<(String, String)>::new();
        let pref = fibo_core::agent::config_dir()
            .unwrap()
            .join("worktree-auto-name");
        let tick = |cx: &mut gpui::AsyncApp| {
            cx.update_window(handle.into(), |_, w, a| {
                let at = workbench::Workbench::visual_auto_box().expect("auto-name box");
                native_click(w, a, at, gpui::MouseButton::Left);
            })
            .unwrap();
        };
        // 0 empty tab, 1 custom base, 2 opt in, 3 and 4 direct, 5 Shift-click to opt out.
        for n in 0..6 {
            match n {
                0 => handle
                    .update(cx, |v, _, cx| v.visual_start_from_empty_tab(cx))
                    .unwrap(),
                1 | 3 | 5 => cx
                    .update_window(handle.into(), |_, w, a| {
                        let at = workbench::Workbench::visual_take_worktree_button()
                            .expect("branch button on the strip next to ＋");
                        native_click_with_modifiers(
                            w,
                            a,
                            at,
                            gpui::MouseButton::Left,
                            gpui::Modifiers {
                                shift: n == 5,
                                ..Default::default()
                            },
                        );
                    })
                    .unwrap(),
                _ => {
                    if n == 4 {
                        // Shift-Enter reopens the picker. Unticking and cancelling must
                        // leave the next ordinary palette action on the direct path.
                        handle
                            .update(cx, |v, w, a| v.visual_first_run_palette("worktree", w, a))
                            .unwrap();
                        wait(400).await;
                        cx.update_window(handle.into(), |_, w, a| {
                            use gpui::InputEvent;
                            w.dispatch_event(
                                gpui::ModifiersChangedEvent {
                                    modifiers: gpui::Modifiers {
                                        shift: true,
                                        ..Default::default()
                                    },
                                    capslock: Default::default(),
                                }
                                .to_platform_input(),
                                a,
                            );
                            w.dispatch_keystroke(gpui::Keystroke::parse("shift-enter").unwrap(), a);
                        })
                        .unwrap();
                        wait(400).await;
                        shot("auto-shift-enter", cx);
                        assert!(
                            handle
                                .update(cx, |v, w, a| v.visual_worktree_focused(w, a))
                                .unwrap()
                        );
                        tick(cx);
                        cx.update_window(handle.into(), |_, w, a| native_escape(w, a))
                            .unwrap();
                        wait(250).await;
                        assert_eq!(std::fs::read_to_string(&pref).unwrap(), "on");
                    }
                    handle
                        .update(cx, |v, w, a| v.visual_first_run_palette("worktree", w, a))
                        .unwrap();
                    wait(400).await;
                    shot(
                        if n == 2 {
                            "palette-worktree"
                        } else {
                            "palette-auto"
                        },
                        cx,
                    );
                    cx.update_window(handle.into(), |_, w, a| {
                        w.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), a);
                    })
                    .unwrap();
                }
            }
            let mut preview = None;
            if matches!(n, 1 | 2 | 5) {
                for _ in 0..60 {
                    wait(100).await;
                    if handle
                        .update(cx, |v, _, a| v.visual_worktree_ready(n == 1, a))
                        .unwrap()
                    {
                        break;
                    }
                }
                let click = |cx: &mut gpui::AsyncApp| {
                    cx.update_window(handle.into(), |_, w, a| {
                        let at = workbench::Workbench::visual_base_button().expect("branch choice");
                        native_click(w, a, at, gpui::MouseButton::Left);
                    })
                    .unwrap();
                };
                if n == 1 {
                    shot("worktree-name", cx);
                    click(cx);
                    wait(250).await;
                    shot("worktree-bases", cx);
                    click(cx);
                    wait(250).await;
                }
                if n == 2 || n == 5 {
                    shot(if n == 2 { "auto-off" } else { "auto-reopen" }, cx);
                    tick(cx);
                    wait(150).await;
                }
                preview = handle
                    .update(cx, |v, _, a| v.visual_worktree_name(a))
                    .unwrap();
                shot(&format!("worktree-ready-{n}"), cx);
                cx.update_window(handle.into(), |_, w, a| {
                    w.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), a);
                })
                .unwrap();
            }
            let mut cwd = String::new();
            for _ in 0..60 {
                wait(250).await;
                let (shown, error) = handle.update(cx, |v, _, _| v.visual_started_in()).unwrap();
                assert_eq!(error, None, "worktree {n}");
                if let Some(shown) = shown
                    && !made.iter().any(|(_, dir)| *dir == shown)
                {
                    cwd = shown;
                    break;
                }
            }
            shot(&format!("{}-terminal-{n}", n + 2), cx);
            assert!(!cwd.is_empty(), "worktree {n} did not launch");
            let name = Path::new(&cwd).file_name().unwrap().to_str().unwrap();
            let checkout = repo.with_file_name("app.worktrees").join(name);
            assert_eq!(Path::new(&cwd), checkout);
            if n == 1 {
                assert_eq!(name, "fix-login");
            } else {
                let mut words = name.split('-');
                for word in words.by_ref().take(2) {
                    assert!(word.bytes().all(|b| b.is_ascii_lowercase()), "{name}");
                }
                assert!(name.contains('-'));
            }
            if n >= 2 {
                assert_eq!(
                    std::fs::read_to_string(&pref).unwrap(),
                    if n == 5 { "off" } else { "on" }
                );
            }
            if let Some(expected) = preview {
                if made
                    .iter()
                    .any(|(_, dir)| Path::new(dir).ends_with(&expected))
                {
                    assert_eq!(name, format!("{expected}-2"));
                } else {
                    assert_eq!(name, expected);
                }
            }
            assert_eq!(checkout.join("main-only").exists(), n != 1);
            let branch = std::process::Command::new("git")
                .args(["-C", &cwd, "branch", "--show-current"])
                .output()
                .unwrap();
            assert_eq!(branch.stdout, format!("fibo/{name}\n").as_bytes());
            assert_eq!(
                std::fs::read_to_string(checkout.join("README")).unwrap(),
                "app\n"
            );
            std::fs::write(checkout.join("README"), format!("session {n}\n")).unwrap();
            made.push(("app".into(), cwd));
            assert_eq!(
                handle
                    .update(cx, |v, _, _| v.visual_worktree_terminals())
                    .unwrap(),
                made
            );
        }
        // Both the keyboard and the menu action must leave the running shell intact.
        for key in ["escape", "cmd-w", "close"] {
            handle
                .update(cx, |v, w, a| v.new_worktree(false, w, a))
                .unwrap();
            wait(300).await;
            assert!(
                handle
                    .update(cx, |v, _, a| v.visual_worktree_name(a))
                    .unwrap()
                    .is_some()
            );
            if key == "escape" {
                for shortcut in ["cmd-]", "cmd-1", "cmd-p"] {
                    cx.update_window(handle.into(), |_, w, a| {
                        w.dispatch_keystroke(gpui::Keystroke::parse(shortcut).unwrap(), a);
                    })
                    .unwrap();
                    wait(150).await;
                    assert!(
                        handle
                            .update(cx, |v, w, a| v.visual_worktree_focused(w, a))
                            .unwrap(),
                        "{shortcut} moved focus out of the worktree dialog"
                    );
                }
            }
            if key == "close" {
                assert!(
                    handle
                        .update(cx, |v, w, a| v.visual_shortcut("close", w, a))
                        .unwrap()
                );
            } else {
                cx.update_window(handle.into(), |_, w, a| {
                    w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), a);
                })
                .unwrap();
            }
            wait(300).await;
            assert!(
                handle
                    .update(cx, |v, _, a| v.visual_worktree_name(a))
                    .unwrap()
                    .is_none(),
                "{key} left the worktree dialog open"
            );
            assert_eq!(
                handle
                    .update(cx, |v, _, _| v.visual_worktree_terminals())
                    .unwrap(),
                made,
                "{key} closed a terminal"
            );
        }
        assert_eq!(
            std::fs::read_dir(repo.with_file_name("app.worktrees"))
                .unwrap()
                .count(),
            made.len()
        );
        for (n, (_, cwd)) in made.iter().enumerate() {
            let body = std::fs::read_to_string(Path::new(cwd).join("README")).unwrap();
            assert_eq!(body, format!("session {n}\n"));
        }
        assert_eq!(
            std::fs::read_to_string(repo.join("README")).unwrap(),
            "app\n"
        );
        // Leave the first two in use. Release only the final clean checkout,
        // then inspect the same local scan and marker the diagnostics view renders.
        let finished = &made.last().unwrap().1;
        let name = Path::new(finished).file_name().unwrap().to_str().unwrap();
        std::fs::write(Path::new(finished).join("README"), "app\n").unwrap();
        let pane = handle.update(cx, |v, _, _| v.visual_shown_pane()).unwrap();
        pane.update(cx, |pane, a| pane.visual_type("exit\r", a));
        wait(900).await;
        handle
            .update(cx, |v, w, a| {
                v.visual_open_diagnostics(w, a);
                v.visual_scan_worktrees(a);
            })
            .unwrap();
        let mut rows = None;
        for _ in 0..100 {
            wait(150).await;
            rows = handle
                .update(cx, |v, _, a| v.visual_worktree_rows(a))
                .unwrap();
            if rows.is_some() {
                break;
            }
        }
        shot("diagnostics-worktree", cx);
        assert_eq!(
            rows,
            Some(vec![(
                finished.clone(),
                format!("fibo/{name}"),
                true,
                Some(t!("Fibo 为会话建的"))
            )])
        );
        cx.update_window(handle.into(), |_, w, a| {
            w.dispatch_keystroke(gpui::Keystroke::parse("escape").unwrap(), a);
        })
        .unwrap();
        let plain = repo.parent().unwrap().to_str().unwrap();
        handle
            .update(cx, |v, _, a| v.visual_add_space("plain", plain, a))
            .unwrap();
        wait(800).await;
        handle
            .update(cx, |v, _, a| v.visual_pick_space("plain", a))
            .unwrap();
        wait(500).await;
        workbench::Workbench::visual_take_worktree_button();
        shot("plain", cx);
        assert_eq!(
            handle
                .update(cx, |v, _, a| (
                    v.visual_worktree_offered(a),
                    workbench::Workbench::visual_take_worktree_button()
                ))
                .unwrap(),
            (false, None)
        );
        eprintln!("worktree evidence PASS: {made:?}");
        cx.update(|cx| cx.quit());
    })
    .detach();
    true
}
