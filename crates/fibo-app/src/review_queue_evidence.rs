//! MOORING_REVIEW_QUEUE_EVIDENCE=1, run by scripts/todo-demo.py: 逐个验收's table of states
//! with real keys and a real click, each checked against the host's copy of the workspace.
//! Use MOORING_REVIEW_QUEUE_EVIDENCE=output for the failed-test follow-up walk,
//! =reply for the reply box, or =navigation for the exits that keep the remaining review items.
//! Simulated agents, no model, its own host and HOME.
use super::*;
use gpui::WindowHandle;
use std::path::Path;
use std::time::Duration;
use workbench::Workbench;

pub(super) fn start(handle: WindowHandle<Workbench>, directory: &Path, cx: &mut App) -> bool {
    let Ok(walk) = std::env::var("MOORING_REVIEW_QUEUE_EVIDENCE") else {
        return false;
    };
    if walk == "git-changes" {
        Workbench::visual_git_changes_evidence(handle, directory, native_click, cx);
        return true;
    }
    if walk == "reply" {
        Workbench::visual_reply_evidence(handle, directory, cx);
        return true;
    }
    if walk == "git-revert" {
        Workbench::visual_revert_evidence(handle, directory, native_click, cx);
        return true;
    }
    let directory = directory.to_owned();
    cx.spawn(async move |cx| {
        let executor = cx.background_executor().clone();
        let wait = move |ms| executor.timer(Duration::from_millis(ms));
        wait(2500).await;
        std::fs::create_dir_all(&directory).unwrap();
        let mut fails = 0;
        macro_rules! frame {
            () => {
                cx.update_window(handle.into(), |_, w, a| {
                    w.refresh();
                    w.draw(a).clear(a);
                })
                .unwrap()
            };
        }
        macro_rules! shot {
            ($name:expr) => {
                cx.update_window(handle.into(), |_, w, a| {
                    w.refresh();
                    w.draw(a).clear(a);
                    w.render_to_image()
                        .unwrap()
                        .save(directory.join(format!("{}.png", $name)))
                        .unwrap();
                })
                .unwrap()
            };
        }
        macro_rules! state {
            ($step:expr) => {{
                handle
                    .update(cx, |v, w, c| v.visual_review($step, w, c))
                    .unwrap();
                wait(700).await;
                frame!();
                handle.update(cx, |v, w, c| v.visual_review("", w, c)).unwrap()
            }};
        }
        macro_rules! key {
            ($k:expr) => {{
                frame!();
                cx.update_window(handle.into(), |_, w, a| {
                    w.dispatch_keystroke(gpui::Keystroke::parse($k).unwrap(), a);
                })
                .unwrap();
                state!("")
            }};
        }
        macro_rules! check {
            ($name:expr, $ok:expr, $got:expr) => {{
                let ok: bool = $ok;
                eprintln!("{} {}", if ok { "PASS" } else { "FAIL" }, $name);
                if !ok {
                    eprintln!("  got {}", $got);
                    fails += 1;
                }
            }};
        }
        let has = |s: &str, title: &str, want: &str| {
            s.split('"')
                .any(|row| row.starts_with(&format!("{title}|")) && row.contains(want))
        };

        state!("board");
        state!("start");
        let s = key!("l");
        check!("a delay form opens over the review queue", s.contains("defer_form=true") && s.contains("queue=6"), s);
        let by_key = key!("cmd-shift-o");
        key!("escape");

        state!("board");
        state!("start");
        key!("l");
        frame!();
        let toggle = handle.update(cx, |v, _, _| v.visual_toggle_point()).unwrap();
        cx.update_window(handle.into(), |_, w, a| {
            native_click(w, a, toggle, gpui::MouseButton::Left)
        })
        .unwrap();
        let by_click = state!("");
        check!(
            "the overview shortcut and button both leave the queue under the delay form",
            [&by_key, &by_click].into_iter().all(|s| s.contains("overview=false")
                && s.contains("queue=0") && s.contains("defer_form=true")),
            format!("keyboard={by_key}; click={by_click}")
        );
        key!("escape");

        let s = state!("board");
        shot!("1-board");
        check!("the board offers 逐个验收", s.contains("button=true"), s);
        frame!();
        cx.update_window(handle.into(), |_, w, a| {
            native_click(w, a, gpui::point(px(934.), px(129.)), gpui::MouseButton::Left)
        })
        .unwrap();
        let s = state!("");
        shot!("2-queue");
        check!(
            "a real click on the button queues only the finished turns: 6, no question",
            s.contains("queue=6") && s.contains("review=true") && s.contains("index=0"),
            s
        );
        let first = s.split("current=Some(\"").nth(1).unwrap().split('"').next().unwrap().to_owned();
        macro_rules! review_click {
            ($index:expr) => {{
                frame!();
                if let Some(point) = handle.update(cx, |v, _, _| v.visual_review_output_point($index)).unwrap() {
                    cx.update_window(handle.into(), |_, w, a| {
                        native_click(w, a, point, gpui::MouseButton::Left)
                    }).unwrap();
                }
                state!("")
            }}
        }
        if walk == "changes" {
            let files = |cx: &mut gpui::AsyncApp| {
                handle.update(cx, |v, _, c| v.visual_review_change_files(c)).unwrap()
            };
            let same_card = |state: &str| {
                state.contains("queue=6") && state.contains("index=0") && state.contains(&format!("current=Some({first:?})"))
            };
            let opened = review_click!(0);
            let actual = files(cx).unwrap_or_default();
            check!("the card button reads this turn's recorded file without leaving the queue",
                same_card(&opened) && actual.iter().any(|file| file.ends_with("/review-example.txt")),
                format!("{opened}; files={actual:?}"));
            shot!("2a-changes");
            let focus = |cx: &mut gpui::AsyncApp| {
                handle.update(cx, |v, w, c| v.visual_review_change_focus(w, c)).unwrap()
            };
            check!("the review diff initially has focus", focus(cx) == (true, false), format!("{:?}", focus(cx)));
            state!("workspace-update");
            check!("a workspace update keeps the review diff focused", focus(cx) == (true, false), format!("{:?}", focus(cx)));
            key!("cmd-f");
            check!("command-F focuses the file filter", focus(cx) == (false, true), format!("{:?}", focus(cx)));
            state!("workspace-update");
            check!("a workspace update keeps the file filter focused", focus(cx) == (false, true), format!("{:?}", focus(cx)));
            key!("escape");
            let blocked = key!("enter");
            check!("Enter in the diff cannot complete the current card",
                same_card(&blocked) && blocked.contains("review_changes=true"), blocked);
            let closed = key!("escape");
            check!("escape returns to the same review card",
                same_card(&closed) && closed.contains("review_changes=false"), closed);

            let opened = key!("d");
            check!("D opens the same diff", same_card(&opened) && opened.contains("review_changes=true"), opened);
            let closed = key!("cmd-w");
            check!("command-W closes the diff before the review queue",
                same_card(&closed) && closed.contains("review_changes=false"), closed);

            let next = state!("skip");
            let empty = key!("d");
            let actual = files(cx);
            check!("a different card with no changes displays the empty diff",
                next.contains("index=1") && empty.contains("review_changes=true") && actual == Some(Vec::new()),
                format!("{empty}; files={actual:?}"));
            shot!("2b-empty-changes");
            let closed = key!("escape");
            check!("empty diff also returns to its card", closed.contains("index=1") && closed.contains("review_changes=false"), closed);
            eprintln!("review-changes evidence: {fails} failures");
            cx.update(|a| a.quit());
            return;
        }
        if walk == "branch" {
            let branches = |cx: &mut gpui::AsyncApp| handle.update(cx, |v, _, _| v.visual_review_branches()).unwrap();
            review_click!(0);
            state!("query:回归分支");
            let choices = handle.update(cx, |v, _, c| v.visual_branch_options(c)).unwrap();
            check!("same-title branches are separate candidates", choices == ["demo-7", "demo-10"], format!("{choices:?}"));
            shot!("2a-branch-picker");
            key!("escape");
            check!("escaping the picker changes no association", branches(cx).is_empty(), format!("{:?}", branches(cx)));

            review_click!(0);
            state!("query:fixture-missing-branch");
            let s = key!("enter");
            check!("Enter on no result leaves review and branches alone", s.contains("queue=6") && branches(cx).is_empty(), s);
            state!("query:demo-7");
            let s = key!("enter");
            let reports = branches(cx);
            check!("the parent shows only the chosen branch's actual reply",
                s.contains("index=0") && reports == [("demo-7".to_owned(), fibo_core::model::Outcome::Open, "已复核边界条件，回归通过。".to_owned())],
                format!("{reports:?}"));
            shot!("2b-branch-report");

            let s = review_click!(1);
            let opened = handle.update(cx, |v, _, _| v.visual_branch_tab("demo-7")).unwrap();
            check!("the report opens the linked conversation and parks review",
                s.contains("rest=6") && opened, s);
            let s = state!("start");
            check!("continuing review returns to the same parent", s.contains("index=0") && s.contains(&format!("current=Some(\"{first}\")")), s);

            review_click!(2);
            check!("unlink removes that relationship", branches(cx).is_empty(), format!("{:?}", branches(cx)));
            review_click!(0);
            state!("query:demo-10");
            key!("enter");
            let reports = branches(cx);
            check!("an abandoned linked branch does not invent a reply",
                reports == [("demo-10".to_owned(), fibo_core::model::Outcome::Abandoned, String::new())],
                format!("{reports:?}"));
            shot!("2c-abandoned-branch");
            eprintln!("review branch evidence fails={fails}");
            cx.update(|a| a.quit());
            return;
        }
        if walk == "output" {
            let quote = "review-source-marker: expected Escape focus";
            macro_rules! output {
                () => { handle.update(cx, |v, _, c| v.visual_review_output_status(c)).unwrap() }
            }
            review_click!(0);
            let mut evidence = output!();
            for _ in 0..8 {
                if evidence != "loading" { break }
                state!("");
                evidence = output!();
            }
            shot!("2a-test-output");
            check!("the failed test opens its exact log output", evidence.contains(quote), evidence);
            let s = key!("enter");
            check!("Enter in output does not complete the review", s.contains("index=0") && has(&s, &first, "live=true"), s);
            review_click!(1);
            frame!();
            cx.update_window(handle.into(), |_, w, a| {
                for key in ["cmd-a", "r", "e", "c", "h", "e", "c", "k"] {
                    w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), a);
                }
            }).unwrap();
            let evidence = output!();
            shot!("2b-follow-up-draft");
            check!("the focused draft accepts typing and keeps the exact quote", evidence.contains("draft=\"recheck\"") && evidence.contains(quote), evidence);
            review_click!(2);
            let evidence = output!();
            check!("the draft source returns to the same log output", evidence.contains(quote) && !evidence.starts_with("draft="), evidence);
            review_click!(1);
            let copy = handle.update(cx, |_, _, c| c.read_from_clipboard()).unwrap();
            review_click!(3);
            let copied = handle.update(cx, |_, _, c| {
                c.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default()
            }).unwrap();
            check!("copy carries the edited request and preserved quote", copied.starts_with("recheck\n") && copied.contains(quote) && copied.contains("cargo test --lib shortcuts"), format!("{} bytes copied", copied.len()));
            let s = key!("escape");
            check!("Esc returns to the same review item", s.contains("index=0") && s.contains("queue=6") && output!().is_empty(), s);
            review_click!(0);
            let evidence = output!();
            check!("reopening the failure keeps its draft", evidence.contains("draft=\"recheck\"") && evidence.contains(quote), evidence);
            let s = review_click!(4);
            check!("copy and open leaves the queue for this same session",
                s.contains("overview=false") && s.contains("rest=6") && has(&s, &first, "tab=true"), s);
            if let Some(copy) = copy {
                handle.update(cx, |_, _, c| c.write_to_clipboard(copy)).unwrap();
            }
            let s = state!("start");
            check!("resuming review restores the original item", s.contains("index=0") && s.contains(&format!("current=Some(\"{first}\")")), s);
            eprintln!("review output evidence fails={fails}");
            cx.update(|a| a.quit());
            return;
        }
        if walk == "navigation" {
            for (entry, shot) in [
                ("cmd-1", "navigation-existing-tab"),
                ("cmd-t", "navigation-new-tab"),
                ("palette-new", "navigation-palette-new"),
                ("palette-task", "navigation-palette-task"),
            ] {
                state!("board");
                state!("start");
                let before = state!("skip");
                let current = before.split("current=").nth(1).unwrap().split(" here=").next().unwrap();
                let (previous_tab, _, _) = handle.update(cx, |v, _, _| v.visual_review_destination()).unwrap();
                let opened = match entry {
                    "cmd-1" => key!("cmd-1"),
                    "cmd-t" => key!("cmd-t"),
                    "palette-new" => {
                        key!("cmd-p");
                        // The two actions above the first session are New and Next Waiting.
                        key!("up");
                        key!("up");
                        key!("enter")
                    }
                    _ => {
                        key!("cmd-p");
                        state!("query:周五前交报销单");
                        key!("enter")
                    }
                };
                shot!(shot);
                let (tab, panes, task) = handle.update(cx, |v, _, _| v.visual_review_destination()).unwrap();
                let destination = match entry {
                    "palette-task" => task.as_deref() == Some("t2"),
                    "cmd-1" => tab.is_some() && panes == 1,
                    _ => tab != previous_tab && panes == 1,
                };
                check!(
                    format!("{entry} opens the destination instead of the review queue"),
                    destination && opened.contains("overview=false")
                        && opened.contains("queue=0") && opened.contains("rest=5"),
                    format!("{opened} tab={tab:?} panes={panes} task={task:?}")
                );
                state!("board");
                let resumed = state!("start");
                check!(
                    format!("{entry} can resume at the same review item"),
                    resumed.contains("index=0") && resumed.contains(&format!("current={current} here=")),
                    resumed
                );
            }
            eprintln!("review navigation evidence fails={fails}");
            cx.update(|a| a.quit());
            return;
        }
        let s = key!("enter");
        check!(
            "Enter marks it, moves on and closes its stopped terminal",
            s.contains("index=1")
                && has(&s, &first, "Completed")
                && has(&s, &first, "live=false"),
            s
        );
        let second = s.split("current=Some(\"").nth(1).unwrap().split('"').next().unwrap().to_owned();
        let s = key!("backspace");
        check!(
            "Backspace abandons, moves on, leaves the terminal",
            s.contains("index=2")
                && has(&s, &second, "Abandoned")
                && has(&s, &second, "live=true"),
            s
        );
        let third = s.split("current=Some(\"").nth(1).unwrap().split('"').next().unwrap().to_owned();
        let s = key!("l");
        check!("L asks when to look again", s.contains("defer_form=true"), s);
        let s = key!("escape");
        check!(
            "Esc in the form leaves the queue where it was",
            s.contains("index=2")
                && s.contains("defer_form=false")
                && s.contains("queue=6")
                && s.contains("overview=true"),
            s
        );
        key!("l");
        frame!();
        cx.update_window(handle.into(), |_, w, a| {
            native_click(w, a, gpui::point(px(436.), px(292.)), gpui::MouseButton::Left)
        })
        .unwrap();
        let s = state!("");
        check!(
            "取消 in the form does the same",
            s.contains("index=2") && s.contains("defer_form=false") && s.contains("overview=true"),
            s
        );
        // A turn starts behind the card: the host now reads 在跑.
        let log = handle.update(cx, |v, _, _| v.visual_review_log()).unwrap().unwrap();
        let mut text = std::fs::read_to_string(&log).unwrap();
        text.push_str(&format!(
            "{{\"timestamp\":{},\"type\":\"event_msg\",\"payload\":{{\"type\":\"task_started\",\"turn_id\":\"evidence\"}}}}\n",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
        ));
        std::fs::write(&log, text).unwrap();
        let mut s = String::new();
        for _ in 0..40 {
            s = state!("");
            if s.contains("blocked=Some(\"running\")") {
                break;
            }
        }
        shot!("3-blocked");
        check!("a card that started a turn says so", s.contains("blocked=Some(\"running\")"), s);
        for k in ["enter", "backspace", "l"] {
            s = key!(k);
        }
        check!(
            "no key marks a card whose turn is no longer finished",
            s.contains("index=2") && has(&s, &third, "Open") && has(&s, &third, "live=true")
                && s.contains("defer_form=false"),
            s
        );
        let s = state!("skip");
        check!("skip moves past it unmarked", s.contains("index=3") && has(&s, &third, "Open"), s);
        let s = key!("escape");
        check!(
            "Esc goes back to the board and closes nothing more",
            s.contains("overview=true") && s.contains("queue=0") && has(&s, &third, "live=true"),
            s
        );
        let s = state!("start");
        check!(
            "the queue again holds what is left: the 3 not reached",
            s.contains("queue=3") && s.contains("index=0"),
            s
        );
        // Reached from outside the queue, a session leaves it as 继续 does, the 3 kept to
        // come back to; before #614 the queue's page came back over it the next frame.
        let s = state!("open:给列表加键盘导航");
        shot!("3-opened");
        check!(
            "a session opened from outside the queue shows in its tab, the 3 kept",
            s.contains("overview=false")
                && s.contains("queue=0")
                && s.contains("rest=3")
                && has(&s, "给列表加键盘导航", "tab=true"),
            s
        );
        state!("board");
        state!("start");
        let s = key!("cmd-j");
        check!(
            "cmd-j in the queue lands on the question it picks, out of the queue",
            s.contains("overview=false")
                && s.contains("queue=0")
                && s.contains("rest=3")
                && (has(&s, "推送前确认 PR 标题", "tab=true") || has(&s, "确认迁移脚本权限", "tab=true")),
            s
        );
        state!("board");
        state!("start");
        let s = state!(&format!("enter:{first}"));
        check!(
            "the card of a session with no terminal leaves the queue for the board's",
            s.contains("overview=true")
                && s.contains("queue=0")
                && s.contains("rest=3")
                && s.contains(&format!("here=Some({first:?})")),
            s
        );
        state!("board");
        let s = state!("start");
        check!(
            "coming back to the queue finds the same 3",
            s.contains("queue=3") && s.contains("index=0"),
            s
        );
        let s = key!("c");
        check!(
            "C opens the conversation, leaves the queue and keeps the 3",
            s.contains("overview=false") && s.contains("queue=0") && s.contains("rest=3"),
            s
        );
        state!("board");
        let s = state!("start");
        let fourth = s.split("current=Some(\"").nth(1).unwrap().split('"').next().unwrap().to_owned();
        key!("l");
        let s = state!("defersave");
        check!(
            "saving the form puts it off, moves on, and the keys work again",
            s.contains("index=1") && s.contains("overview=true") && has(&s, &fourth, "Deferred"),
            s
        );
        let mut last = String::new();
        for _ in 0..2 {
            last = key!("enter");
        }
        shot!("4-finished");
        check!(
            "the last one leaves 这一轮已处理完 and no button on the board",
            last.contains("index=3") && last.contains("current=None") && last.contains("button=false"),
            last
        );
        let s = key!("escape");
        for title in ["推送前确认 PR 标题", "确认迁移脚本权限"] {
            check!(
                format!("{title}: a question is never touched"),
                has(&s, title, "Open") && has(&s, title, "waiting") && has(&s, title, "live=true"),
                s
            );
        }
        eprintln!("review queue evidence fails={fails}");
        cx.update(|a| a.quit());
    })
    .detach();
    true
}
