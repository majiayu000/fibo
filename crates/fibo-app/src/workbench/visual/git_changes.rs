//! A real window opens Git diffs from three shell tabs and the demo's live socket.
use super::*;
use gpui::{App, AsyncApp, Pixels, Point, WindowHandle};

impl Workbench {
    pub(crate) fn visual_git_changes_evidence(
        handle: WindowHandle<Self>,
        directory: &std::path::Path,
        click: fn(&mut Window, &mut App, Point<Pixels>, gpui::MouseButton),
        cx: &mut App,
    ) {
        let directory = directory.to_owned();
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let wait = move |ms| executor.timer(Duration::from_millis(ms));
            wait(2300).await;
            std::fs::create_dir_all(&directory).unwrap();
            let mut failures = 0;
            let mut check = |message, ok| {
                eprintln!("{} {message}", if ok { "PASS" } else { "FAIL" });
                failures += usize::from(!ok);
            };
            let draw = |cx: &mut AsyncApp| {
                cx.update_window(handle.into(), |_, w, app| {
                    w.refresh();
                    w.draw(app).clear(app);
                })
                .unwrap();
            };
            let shot = |file: &str, cx: &mut AsyncApp| {
                cx.update_window(handle.into(), |_, window, _| {
                    window
                        .render_to_image()
                        .unwrap()
                        .save(directory.join(file))
                        .unwrap();
                })
                .unwrap();
            };
            for (index, name) in ["alpha", "beta", "outside"].into_iter().enumerate() {
                let terminal = format!("git-{name}");
                handle
                    .update(cx, |workbench, window, cx| {
                        workbench.show_tab(&terminal, window, cx)
                    })
                    .unwrap();
                wait(650).await;
                let _ = Self::visual_take_git_button(&terminal);
                draw(cx);
                check(
                    "fixture pane has no Agent conversation",
                    handle
                        .update(cx, |v, _, _| v.pane_session(&terminal).is_none())
                        .unwrap(),
                );
                if index == 0 {
                    shot("01-shell.png", cx);
                }
                let button = Self::visual_take_git_button(&terminal);
                check("shell header offers Git changes", button.is_some());
                let Some(button) = button else { continue };
                cx.update_window(handle.into(), |_, window, cx| {
                    click(window, cx, button, gpui::MouseButton::Left)
                })
                .unwrap();

                let mut loaded = None;
                for _ in 0..45 {
                    loaded = handle
                        .update(cx, |v, _, cx| v.visual_git_location(&terminal, cx))
                        .unwrap();
                    if loaded.is_some() {
                        break;
                    }
                    wait(100).await;
                    draw(cx);
                }
                if name == "outside" {
                    check(
                        "non-Git shell explains the missing worktree",
                        loaded == Some(None),
                    );
                    draw(cx);
                    shot("04-outside-git.png", cx);
                    continue;
                }
                check(
                    "the selected shell resolves to its own repo root",
                    loaded
                        .flatten()
                        .is_some_and(|root| root.ends_with(&terminal)),
                );
                let mut patches = Vec::new();
                for _ in 0..3 {
                    for _ in 0..20 {
                        wait(100).await;
                        if let Some(file) = handle
                            .update(cx, |v, window, cx| {
                                v.visual_changes(&terminal, window, cx).file
                            })
                            .unwrap()
                        {
                            patches.push(file);
                            break;
                        }
                    }
                    draw(cx);
                    if patches.len() == 1 {
                        shot(
                            if index == 0 {
                                "02-alpha.png"
                            } else {
                                "03-beta.png"
                            },
                            cx,
                        );
                    }
                    cx.update_window(handle.into(), |_, window, cx| {
                        window.dispatch_keystroke(gpui::Keystroke::parse("tab").unwrap(), cx);
                    })
                    .unwrap();
                }
                for (path, suffix) in [
                    ("edited.txt", "shell"),
                    ("staged.txt", "staged"),
                    ("untracked.txt", "untracked"),
                ] {
                    let expected = format!("{name} {suffix}");
                    let actual = patches.iter().find(|file| file.path == path);
                    check(
                        "selected file contains the real Git addition",
                        actual.is_some_and(|file| {
                            file.hunks
                                .iter()
                                .flat_map(|h| &h.lines)
                                .any(|line| line.text == expected)
                        }),
                    );
                    eprintln!(
                        "{terminal}: {path} = {expected:?}, found={}",
                        actual.is_some()
                    );
                }
            }
            eprintln!("git-changes evidence: {failures} failures");
            cx.update(|app| app.quit());
        })
        .detach();
    }
}

mod revert;
