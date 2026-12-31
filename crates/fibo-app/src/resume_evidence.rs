//! MOORING_RESUME_EVIDENCE: a conversation comes back once, against a real host killed for
//! real. Each step saves a picture and is checked against the host's workspace:
//! 1. clicking a conversation whose pane was lost reopens it in that tab, no new tab;
//! 2. Continue without a working CLI returns to the pane and preserves its outcome;
//! 3. a lost pane whose conversation already runs elsewhere is a shell (ebf2bcbb): showing it
//!    never runs that conversation a second time;
//! 4. showing a lost pane whose conversation you marked done removes it, starting nothing;
//! 5. closing a tab beside a lost one shows that one and starts nothing until it is picked.
//!
//! The restart itself closes the tabs with nothing to pick up, and the rest keep the names
//! of their conversations.
//!
//! `MOORING_RESUME_EVIDENCE=space` exercises search opening a live Agent without a tab.
//!
//! Run with PATH=/usr/bin:/bin and a scratch HOME: the resumes find no `claude` and stay
//! in their shell.
use super::*;
use gpui::WindowHandle;
use std::time::Duration;
use workbench::Workbench;

pub(super) fn start(
    handle: Option<WindowHandle<Workbench>>,
    evidence: Option<PathBuf>,
    cx: &mut App,
) -> bool {
    let (Some(handle), Some(directory)) = (handle, evidence) else {
        return false;
    };
    let Ok(mode) = std::env::var("MOORING_RESUME_EVIDENCE") else {
        return false;
    };
    cx.spawn(async move |cx| {
        let executor = cx.background_executor().clone();
        let wait = move |ms| executor.timer(Duration::from_millis(ms));
        wait(1500).await;
        std::fs::create_dir_all(&directory).unwrap();
        let socket = handle.update(cx, |v, _, _| v.visual_socket()).unwrap();
        let root = socket.parent().unwrap().to_owned();
        let runtime = root.display().to_string();
        let call = |r: Request| rpc(&socket, &r).unwrap();
        let workspace = || match call(Request::Workspace) {
            Reply::Workspace(w) => w,
            x => panic!("{x:?}"),
        };
        let w = workspace();
        let space = match w.spaces.first() {
            Some(s) => s.id.clone(),
            None => {
                call(Request::Edit {
                    request: None,
                    edit: Edit::AddSpace(Space {
                        id: "s".into(),
                        name: "Tests".into(),
                        cwd: "/tmp".into(),
                    }),
                });
                "s".into()
            }
        };
        let logs = PathBuf::from(std::env::var_os("CLAUDE_CONFIG_DIR").expect("scratch config"))
            .join("projects/-tmp");
        std::fs::create_dir_all(&logs).unwrap();
        let claude = root.join("claude");
        let _ = std::os::unix::fs::symlink("/bin/sh", &claude);
        let session = |n: u32| format!("{:08x}-0000-4000-8000-00000000000{n}", std::process::id());
        // A Claude stand-in with a finished turn, or a plain shell without a session.
        let launch = |tid: &str, cli: Option<&str>, space: &str, place: bool| {
            let argv = match cli {
                Some(id) => {
                    let at = fibo_core::content::now();
                    let row = serde_json::json!({"type":"user","sessionId":id,"uuid":"u0","cwd":"/tmp","entrypoint":"cli","userType":"external","timestamp":at,"message":{"content":tid}});
                    let log = logs.join(format!("{id}.jsonl"));
                    let reply = serde_json::json!({"type":"assistant","sessionId":id,"uuid":"a0","timestamp":at,"message":{"stop_reason":"end_turn","content":[{"type":"text","text":"整理好了，请核对。"}]}});
                    let transcript = if tid == "asked" {
                        format!("{row}\n{reply}\n")
                    } else {
                        format!("{row}\n")
                    };
                    std::fs::write(&log, transcript).unwrap();
                    let script = format!("printf '%s\\n' '⏺ {tid}'; sleep 600");
                    vec![
                        "/bin/sh".into(),
                        "-c".into(),
                        format!("exec '{}' -c \"$0\" fixture --session-id {id}", claude.display()),
                        script,
                    ]
                }
                None => vec!["/bin/sh".into(), "-c".into(), "sleep 600".into()],
            };
            call(Request::Launch {
                colors: None,
                id: tid.into(),
                space: space.into(),
                argv,
                cwd: "/tmp".into(),
                cols: 100,
                rows: 30,
                scheme: Default::default(),
                start: None,
            });
            if place {
                call(Request::Edit {
                    request: None,
                    edit: Edit::CreateTab {
                        tab: Tab {
                            id: format!("tab-{tid}"),
                            space: space.into(),
                            default_task: None,
                            title: tid.into(),
                            layout: Some(Layout::Leaf(tid.into())),
                        },
                    },
                });
            }
        };
        let bound = |cli: &str, tid: &str| {
            workspace().agent_sessions.iter().any(|s| {
                s.cli_session_id == cli && s.current && s.terminal.as_deref() == Some(tid)
            })
        };
        let shot = |name: &str, cx: &mut gpui::AsyncApp| {
            cx.update_window(handle.into(), |_, w, a| {
                w.refresh();
                w.draw(a).clear(a);
                w.render_to_image().unwrap().save(directory.join(name)).unwrap();
            })
            .unwrap();
        };
        let (one, two, three, four, six) = (session(1), session(2), session(3), session(4), session(6));
        launch("shell", None, &space, true);
        if mode == "space" {
            wait(750).await;
            handle.update(cx, |v, _, a| v.visual_peek_show_tab("shell", a)).unwrap();
            // The palette finds a PTY that has a conversation and belongs to another
            // space, but has no tab yet. Open it through the same Enter binding as the user.
            let elsewhere = "resume-elsewhere";
            call(Request::Edit {
                request: None,
                edit: Edit::AddSpace(Space { id: elsewhere.into(), name: elsewhere.into(), cwd: "/tmp".into() }),
            });
            let unplaced = "resumeunplaced";
            let five = session(5);
            launch(unplaced, Some(&five), elsewhere, false);
            for _ in 0..40 {
                if bound(&five, unplaced) {
                    break;
                }
                wait(250).await;
            }
            assert!(bound(&five, unplaced));
            let before = workspace();
            assert!(before.terminal_tab(unplaced).is_none());
            let previous = handle.update(cx, |v, w, a| v.visual_focus_state(w, a)).unwrap();
            assert_eq!(previous.space, space);
            for _ in 0..40 {
                if handle.update(cx, |v, _, _| v.visual_revision()).unwrap() >= before.revision {
                    break;
                }
                wait(250).await;
            }
            let key = |key, cx: &mut gpui::AsyncApp| {
                cx.update_window(handle.into(), |_, w, a| {
                    w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), a);
                    w.refresh();
                    w.draw(a).clear(a);
                }).unwrap();
            };
            key("cmd-p", cx);
            handle.update(cx, |v, w, a| v.visual_review("query:resumeunplaced", w, a)).unwrap();
            wait(600).await;
            key("enter", cx);
            for _ in 0..40 {
                if workspace().terminal_tab(unplaced).is_some() {
                    break;
                }
                wait(250).await;
            }
            wait(600).await;
            let after = workspace();
            let tab = after.terminal_tab(unplaced).expect("search did not open the existing terminal");
            assert_eq!(tab.space, elsewhere, "search moved a running terminal to the viewed space");
            let shown = handle.update(cx, |v, w, a| v.visual_focus_state(w, a)).unwrap();
            assert_eq!(shown.space, elsewhere);
            assert_eq!(shown.tab.as_deref(), Some(tab.id.as_str()));
            assert_eq!(after.terminals.len(), before.terminals.len(), "search started a second terminal");
            shot("6-search-opens-in-terminal-space.png", cx);
            eprintln!("resume native: search put the existing terminal's tab in its own space PASS");

            cx.update(|cx| cx.quit());
            return;
        }
        launch("click", Some(&one), &space, true);
        launch("show", Some(&two), &space, true);
        launch("asked", Some(&four), &space, true);
        launch("done", Some(&three), &space, true);
        launch("land", Some(&six), &space, true);
        // A bare shell nobody named: what 41 tabs were after one real restart.
        launch("bare", None, &space, true);
        call(Request::Edit {
            request: None,
            edit: Edit::RenameTab { id: "tab-bare".into(), title: String::new() },
        });
        wait(500).await;
        handle.update(cx, |v, _, a| v.visual_peek_show_tab("shell", a)).unwrap();
        for _ in 0..120 {
            if bound(&one, "click")
                && bound(&two, "show")
                && bound(&three, "done")
                && bound(&four, "asked")
                && bound(&six, "land")
            {
                break;
            }
            wait(500).await;
        }
        assert!(bound(&three, "done") && bound(&four, "asked"), "stand-ins never bound");
        assert!(bound(&one, "click") && bound(&two, "show"), "stand-ins never bound");
        assert!(bound(&six, "land"), "stand-ins never bound");
        let mark_done = |cli: &str| {
            let w = workspace();
            let s = w.agent_sessions.iter().find(|s| s.cli_session_id == cli).unwrap();
            call(Request::Edit {
                request: None,
                edit: Edit::SetOutcome {
                    seen: None,
                    id: s.id.clone(),
                    outcome: Outcome::Completed,
                },
            });
        };
        // Marked done while it ran, as the 标记完成 of a pane that then stays behind is.
        mark_done(&four);
        call(Request::Edit {
            request: None,
            edit: Edit::PinTerminal { id: "asked".into(), pinned: true },
        });
        let before = workspace();
        let pid = before.terminals.iter().find(|t| t.id == "asked").unwrap().pid;
        for _ in 0..40 {
            if handle.update(cx, |v, _, _| v.visual_revision()).unwrap() >= before.revision {
                break;
            }
            wait(250).await;
        }
        cx.update(|a| a.set_global(crate::ui::peek::PeekChoice(true)));
        handle.update(cx, |v, w, a| v.visual_click_row(&four, w, a)).unwrap();
        assert_eq!(handle.update(cx, |v, _, _| v.visual_shown_tab()).unwrap().as_deref(), Some("tab-asked"));
        assert!(handle.update(cx, |v, _, _| v.visual_peek_state()).unwrap().is_none());
        let w = workspace();
        assert_eq!(w.terminals.iter().find(|t| t.id == "asked").unwrap().pid, pid);
        assert_eq!(w.agent_sessions.iter().find(|s| s.cli_session_id == four).unwrap().outcome, Outcome::Completed);
        shot("0-pinned-completed-opened.png", cx);
        eprintln!("resume native: clicking a pinned completed row opens the same terminal and preserves completion PASS");
        cx.update(|a| a.set_global(crate::ui::peek::PeekChoice(false)));
        handle.update(cx, |v, _, a| v.visual_peek_show_tab("shell", a)).unwrap();

        // The host dies for real; the app restarts it and the panes come back lost.
        let killed = std::process::Command::new("/usr/bin/pkill")
            .args(["-9", "-f", &format!("fibo serve --runtime {runtime}")])
            .status()
            .unwrap();
        assert!(killed.success(), "no host to kill");
        for _ in 0..40 {
            wait(500).await;
            if handle.update(cx, |v, _, _| v.visual_cut_off()).unwrap() {
                break;
            }
        }
        handle.update(cx, |v, _, a| v.visual_reconnect(a)).unwrap();
        // The window's own view, not the host's: it acts on what it has received. The shown
        // shell reopens by itself first, and nothing else may start while that runs.
        let mut back = false;
        for n in 0..80 {
            wait(500).await;
            // A killed host can come back at or below the revision this window saw, which
            // the window ignores: after 10 s of that, edits walk the host past it.
            let host = rpc(&socket, &Request::Workspace).ok().and_then(|r| match r {
                Reply::Workspace(w) => Some(w.revision),
                _ => None,
            });
            let seen = handle.update(cx, |v, _, _| v.visual_revision()).unwrap();
            if n % 5 == 0 {
                eprintln!("resume native: try {n}: host revision {host:?}, window {seen}");
            }
            if n >= 20 {
                let _ = rpc(
                    &socket,
                    &Request::Edit {
                        request: None,
                        edit: Edit::RenameTab {
                            id: "tab-click".into(),
                            title: format!("click {n}"),
                        },
                    },
                );
            }
            back = handle
                .update(cx, |v, _, _| v.visual_panes_lost(&["click", "show", "done", "asked"], "tab-shell", "shell"))
                .unwrap();
            if back {
                break;
            }
        }
        assert!(back, "the panes never came back as lost");
        wait(800).await;
        shot("1-before.png", cx);
        let w = workspace();
        let mut left: Vec<_> = w.tabs.iter().map(|t| t.id.as_str()).collect();
        left.sort_unstable();
        assert_eq!(
            left,
            ["tab-click", "tab-done", "tab-land", "tab-shell", "tab-show"],
            "the restart keeps the named shell and every open conversation, nothing else"
        );
        for name in ["click", "show", "done", "land"] {
            assert_eq!(w.terminal_tab_title(name), name, "a lost tab lost its name");
        }
        eprintln!("resume native: a restart closes the dead tabs and the rest keep their names PASS");
        let before = w.tabs.len();

        // 1. The click: back into the lost pane's own tab.
        handle.update(cx, |v, w, a| v.visual_open_cli_session(&one, w, a)).unwrap();
        let resumes = |w: &Workspace, cli: &str| {
            w.terminals
                .iter()
                .filter(|t| t.state == ProcessState::Running && t.argv.join(" ").contains(cli))
                .filter(|t| t.argv.iter().any(|a| a.contains("--resume")))
                .map(|t| t.id.clone())
                .collect::<Vec<_>>()
        };
        for _ in 0..40 {
            wait(250).await;
            if !resumes(&workspace(), &one).is_empty() {
                break;
            }
        }
        wait(500).await;
        let w = workspace();
        let started = resumes(&w, &one);
        assert_eq!(started.len(), 1, "expected one resume of the clicked session: {started:?}");
        assert_eq!(w.tabs.len(), before, "the click opened another tab");
        assert_eq!(w.tab_terminals("tab-click"), started, "resumed outside its own tab");
        assert_eq!(handle.update(cx, |v, _, _| v.visual_shown_tab()).unwrap().as_deref(), Some("tab-click"));
        shot("2-clicked-resumed-in-place.png", cx);
        eprintln!("resume native: click reopens in the lost pane's tab PASS");

        // 2. Its tab went with the restart. Continue opens one, but reports no CLI in this
        // fixture's PATH.
        let before = workspace().tabs.len();
        handle.update(cx, |v, w, a| v.visual_continue_cli_session(&four, w, a)).unwrap();
        for _ in 0..40 {
            wait(250).await;
            let w = workspace();
            if !resumes(&w, &four).is_empty() {
                break;
            }
        }
        wait(500).await;
        let w = workspace();
        let started = resumes(&w, &four);
        assert_eq!(started.len(), 1, "expected one resume of the clicked done session: {started:?}");
        assert_eq!(w.tabs.len(), before + 1, "one tab for it");
        let tab = w.terminal_tab(&started[0]).expect("a tab shows it").id.clone();
        assert_eq!(
            w.agent_sessions.iter().find(|s| s.cli_session_id == four).unwrap().outcome,
            Outcome::Completed,
            "the failed CLI erased the completion mark",
        );
        assert_eq!(handle.update(cx, |v, _, _| v.visual_shown_tab()).unwrap().as_deref(), Some(tab.as_str()));
        shot("5-failed-resume-keeps-outcome.png", cx);
        eprintln!("resume native: a failed CLI leaves the previous completion mark PASS");

        // 3. Already running elsewhere: showing the lost pane must not start it again.
        launch("again", Some(&two), &space, true);
        for _ in 0..120 {
            if bound(&two, "again") {
                break;
            }
            wait(500).await;
        }
        assert!(bound(&two, "again"), "the second stand-in never bound");
        wait(500).await;
        handle.update(cx, |v, _, a| v.visual_peek_show_tab("show", a)).unwrap();
        wait(1500).await;
        let w = workspace();
        assert!(resumes(&w, &two).is_empty(), "started the running conversation a second time");
        let shell = w.tab_terminals("tab-show");
        assert!(
            w.terminals.iter().any(|t| t.id == shell[0] && t.state == ProcessState::Running),
            "the lost pane did not come back as a shell"
        );
        assert!(bound(&two, "again"), "the running conversation lost its terminal");
        shot("3-shell-of-a-running-conversation.png", cx);
        eprintln!("resume native: a conversation running elsewhere is not started again PASS");

        // 4. Marked done since the restart: showing its lost pane must not bring it back.
        mark_done(&three);
        let marked = workspace().revision;
        for _ in 0..40 {
            if handle.update(cx, |v, _, _| v.visual_revision()).unwrap() >= marked {
                break;
            }
            wait(250).await;
        }
        handle.update(cx, |v, _, a| v.visual_peek_show_tab("done", a)).unwrap();
        for _ in 0..40 {
            wait(250).await;
            if !workspace().tabs.iter().any(|t| t.id == "tab-done") {
                break;
            }
        }
        wait(1500).await;
        let w = workspace();
        assert!(resumes(&w, &three).is_empty(), "started a conversation marked done");
        assert!(!w.tabs.iter().any(|t| t.id == "tab-done"), "the dead tab stayed behind");
        // The tab that takes over is lost as well. Nobody asked for it, so it stays as it is.
        assert_eq!(handle.update(cx, |v, _, _| v.visual_shown_tab()).unwrap().as_deref(), Some("tab-land"));
        assert!(resumes(&w, &six).is_empty(), "a tab going away started its neighbour");
        shot("4-done-tab-gone.png", cx);
        eprintln!("resume native: lost pane of a done session goes away PASS");

        // 5. The same by hand: × on the tab beside it, then a click on it.
        handle.update(cx, |v, _, a| v.visual_show_tab("tab-show", a)).unwrap();
        wait(500).await;
        let next = handle.update(cx, |v, _, a| v.visual_close_tab(a)).unwrap();
        assert_eq!(next.as_deref(), Some("tab-land"));
        wait(1500).await;
        let w = workspace();
        assert!(!w.tabs.iter().any(|t| t.id == "tab-show"), "the close never landed");
        assert!(resumes(&w, &six).is_empty(), "closing a tab started its neighbour");
        shot("7-closed-onto-a-lost-tab.png", cx);
        handle.update(cx, |v, w, a| v.visual_pick_tab("tab-land", w, a)).unwrap();
        for _ in 0..40 {
            wait(250).await;
            if !resumes(&workspace(), &six).is_empty() {
                break;
            }
        }
        let w = workspace();
        assert_eq!(resumes(&w, &six), w.tab_terminals("tab-land"), "picking it did not resume it");
        eprintln!("resume native: a close starts nothing, picking the tab does PASS");

        cx.update(|cx| cx.quit());
    })
    .detach();
    true
}
