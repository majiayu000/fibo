//! MOORING_REVIEW_QUEUE_EVIDENCE=reply, run by scripts/todo-demo.py: a reply from 逐个验收
//! with real keys, each step checked against the lines the simulated Agent actually read.
use super::*;
use std::path::{Path, PathBuf};
use std::time::Duration;

impl Workbench {
    fn visual_reply_state(&self, window: &Window, cx: &gpui::App) -> String {
        let id = self.overview.cleanup.get(self.overview.cleanup_index);
        let s = id.and_then(|id| (self.workspace.agent_sessions.iter()).find(|s| &s.id == id));
        format!(
            "index={} current={} status={} outcome={} typing={} blocked={} {}",
            self.overview.cleanup_index,
            s.map_or("", |s| &s.cli_session_id),
            s.map_or("", |s| status_of(&self.workspace, s).key()),
            s.map_or(String::new(), |s| format!("{:?}", s.outcome)),
            self.reply_typing(window, cx),
            s.is_some_and(|s| self.queue_blocked(s).is_some()),
            self.visual_reply_draft(cx),
        )
    }

    /// The words of the card in hand as they are once the answer to their send was lost.
    fn visual_reply_lost(&mut self, cx: &mut Context<Self>) {
        let s = self.review_card().expect("a card");
        let (id, now) = (s.id.clone(), Shown::of(&self.workspace, s));
        let draft = self.overview.reply.drafts.get_mut(&id).expect("a draft");
        draft.enter(None, now).expect("sent");
        draft.settle(&Settled::Unknown {
            sent: true,
            error: std::io::Error::other("lost"),
        });
        self.show_draft(&id, cx);
    }

    pub(crate) fn visual_reply_evidence(
        handle: gpui::WindowHandle<Self>,
        directory: &Path,
        cx: &mut gpui::App,
    ) {
        let directory = directory.to_owned();
        let root = PathBuf::from(std::env::var_os("MOORING_REPLY_ROOT").expect("run by todo-demo"));
        let host = std::env::var("MOORING_REPLY_HOST").expect("run by todo-demo");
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
            macro_rules! state {
                () => {{
                    frame!();
                    handle
                        .update(cx, |v, w, c| v.visual_reply_state(w, c))
                        .unwrap()
                }};
            }
            macro_rules! step {
                ($step:expr) => {{
                    handle
                        .update(cx, |v, w, c| v.visual_review($step, w, c))
                        .unwrap();
                    wait(500).await;
                    state!()
                }};
            }
            macro_rules! keys {
                ($($k:expr),+) => {{
                    $(
                        frame!();
                        cx.update_window(handle.into(), |_, w, a| {
                            w.dispatch_keystroke(gpui::Keystroke::parse($k).unwrap(), a);
                        })
                        .unwrap();
                    )+
                    wait(300).await;
                    state!()
                }};
            }
            // Until the window shows it, 10 seconds at most: the check then reports the rest.
            macro_rules! until {
                ($want:expr) => {{
                    let mut s = state!();
                    for _ in 0..50 {
                        if s.contains($want) {
                            break;
                        }
                        wait(200).await;
                        s = state!();
                    }
                    s
                }};
            }
            macro_rules! shot {
                ($name:expr) => {
                    cx.update_window(handle.into(), |_, w, a| {
                        w.refresh();
                        w.draw(a).clear(a);
                        let shot = w.render_to_image().unwrap();
                        shot.save(directory.join(concat!($name, ".png"))).unwrap();
                    })
                    .unwrap()
                };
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
            let said = |cli: &str| {
                std::fs::read_to_string(root.join(format!("said-{cli}"))).unwrap_or_default()
            };
            let current = |s: &str| {
                let id = s.split("current=").nth(1).unwrap();
                id.split(' ').next().unwrap().to_owned()
            };
            let turn = |cli: &str, kinds: &[(&str, &str)]| {
                let log = root.join(format!("log-{cli}"));
                let at = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs();
                let mut text = std::fs::read_to_string(&log).unwrap();
                for (kind, id) in kinds {
                    text.push_str(&format!(
                        "{{\"timestamp\":{at},\"type\":\"event_msg\",\"payload\":{{\"type\":\"{kind}\",\"turn_id\":\"{id}\",\"last_agent_message\":\"One more line changed.\"}}}}\n"
                    ));
                }
                std::fs::write(&log, text).unwrap();
            };

            step!("board");
            let s = step!("start");
            shot!("1-asking-first");
            let first = current(&s);
            check!("a session that asks something comes first", first == "demo-8" || first == "demo-6", s);

            let s = keys!("r");
            check!("R moves the keyboard to an empty box", s.contains("typing=true") && s.contains("text=\"\""), s);
            let s = keys!("enter");
            check!("Enter in an empty box does nothing", s.contains("index=0") && s.contains("outcome=Open"), s);
            let s = keys!("c", "d", "l", "x", "backspace");
            shot!("2-typing");
            check!(
                "C, D, L and Backspace are only text while the box has the keyboard",
                s.contains("index=0") && s.contains("outcome=Open") && s.contains("text=\"cdl\"") && s.contains("typing=true"),
                s
            );
            keys!("enter");
            let s = until!("index=1");
            shot!("3-sent-next");
            check!("Enter sends it and goes to the next card, marking nothing", s.contains("index=1") && s.contains("outcome=Open") && s.contains("typing=true") && s.contains("text=\"\""), s);
            check!("the Agent on the first card read it once", said(&first) == "cdl\n", said(&first));
            let second = current(&s);
            check!("the other session that asks is second", second == "demo-8" || second == "demo-6", s);

            // A turn of its own ends while the user writes.
            keys!("o", "k");
            turn(&second, &[("task_started", "later"), ("task_complete", "later")]);
            wait(4000).await;
            let s = keys!("enter");
            shot!("4-new-turn");
            check!("words written for an older turn are kept, not sent", s.contains("index=1") && s.contains("text=\"ok\"") && s.contains("note=true") && said(&second).is_empty(), s);
            keys!("enter");
            let s = until!("index=2");
            check!("the next Enter sends them to the turn now on screen", s.contains("index=2") && said(&second) == "ok\n", format!("{s} said={:?}", said(&second)));

            let third = current(&s);
            keys!("g", "o");
            turn(&third, &[("task_started", "busy")]);
            until!("status=running");
            let s = keys!("enter");
            shot!("5-running");
            check!("a session at work again takes no reply", s.contains("index=2") && s.contains("text=\"go\"") && said(&third).is_empty(), s);
            let s = keys!("escape");
            check!("Esc leaves the box, not the queue", s.contains("index=2") && s.contains("typing=false"), s);

            // A menu comes up on screen while the user writes; its log says nothing about it.
            let mut s = step!("skip");
            while current(&s) != "demo-7" && !current(&s).is_empty() {
                s = step!("skip");
            }
            keys!("r", "y");
            std::fs::write(root.join("menu"), "").unwrap();
            wait(1500).await;
            let s = keys!("enter");
            shot!("6-menu");
            check!("a menu on screen is never answered by a reply", s.contains("current=demo-7") && s.contains("text=\"y\"") && said("demo-7").is_empty(), s);
            keys!("escape");

            // The answer to a send is lost, and the send never arrived.
            step!("board");
            let mut s = step!("start");
            while [&first, &second, &third].iter().any(|id| **id == current(&s)) || current(&s) == "demo-7" {
                s = step!("skip");
            }
            let lost = current(&s);
            keys!("r", "h", "e", "y");
            handle.update(cx, |v, _, cx| v.visual_reply_lost(cx)).unwrap();
            let s = keys!("enter");
            shot!("7-unsure");
            check!("a lost answer keeps the card and sends nothing on Enter", s.contains("step=unsure") && s.contains("blocked=true") && said(&lost).is_empty(), s);
            handle
                .update(cx, |v, _, cx| {
                    let id = v.overview.reply.of.clone().unwrap();
                    v.ask_reply_again(&id, cx);
                })
                .unwrap();
            let s = until!("step=writing");
            check!("asking again delivers it once and goes on", current(&s) != lost && said(&lost) == "hey\n", format!("{s} said={:?}", said(&lost)));

            // The host stops answering, then goes away.
            let last = current(&s);
            let signal = |name: &str| {
                std::process::Command::new("/bin/kill").args([name, &host]).status().unwrap();
            };
            keys!("h", "i");
            signal("-STOP");
            let s = keys!("enter");
            shot!("8-sending");
            check!("while it is on its way the card says so", s.contains("step=sending") && s.contains("blocked=true"), s);
            let s = keys!("escape", "enter", "backspace");
            check!("and no key marks the card", s.contains("outcome=Open") && s.contains(&format!("current={last}")), s);
            signal("-KILL");
            let s = until!("step=writing");
            shot!("9-host-gone");
            check!("words that never left are back in the box", s.contains("step=writing") && s.contains("text=\"hi\"") && said(&last).is_empty(), s);

            let tally = fibo_core::agent::config_dir().unwrap().join("review-replies.jsonl");
            let tally = std::fs::read_to_string(tally).unwrap_or_default();
            check!("three replies counted, one to a session that asked", tally.lines().count() == 3 && tally.matches("\"asked\":true").count() == 1, tally);
            eprintln!("review reply evidence fails={fails}");
            cx.update(|a| a.quit());
        })
        .detach();
    }
}
