//! 到期自动开工 in a todo's detail: which Agent, in which folder, then the box. What may be
//! ticked and every word come from core (`model/scheduled_start.rs`); the host starts it.
//! A start missed while the machine was off is a question here and on the board's card.
use super::super::forms::{plain, solid};
use super::super::hooks::tick_box;
use super::super::settings::tilde;
use super::*;
use fibo_core::model::{TaskStart, due_label};

/// Picked for one todo and not ticked yet; another todo's detail starts over.
#[derive(Default)]
pub(in crate::workbench) struct DuePick {
    task: String,
    agent: Option<Agent>,
    cwd: Option<String>,
}

impl Workbench {
    pub(super) fn due_panel(&self, task: &Task, cx: &Context<Self>) -> Option<gpui::Div> {
        let at = now();
        let entry = self.workspace.scheduled_for(&task.id);
        let waiting = entry.is_some_and(|e| e.waiting());
        let offer = self.workspace.start_offer(&task.id, at);
        if entry.is_none() && offer.is_none() {
            return None;
        }
        let due = (self.workspace.task_due(&task.id)).map_or(String::new(), |d| due_label(d, at));
        let body = div()
            .px(px(T::S16))
            .py(px(T::S12))
            .flex()
            .flex_col()
            .gap(px(T::S8));
        let body = if waiting {
            let start = entry.and_then(|e| e.start_with());
            let missed = entry.is_some_and(|e| e.missed());
            body.when(!missed, |d| {
                let id = task.id.clone();
                d.child(
                    tick_box("start-when-due", true, t!("到期自动开工").into()).on_click(
                        cx.listener(move |this, _, _, cx| this.set_due_start(&id, None, cx)),
                    ),
                )
            })
            .children(self.due_start_line(&task.id, cx))
            .children(start.map(|s| muted(t!("在 {cwd}", cwd = tilde(&s.cwd)))))
        } else {
            body.children(self.due_start_line(&task.id, cx))
                .when_some(offer, |d, _| d.children(self.due_choice(task, cx)))
        };
        Some(
            panel()
                .child(panel_head(t!("到期自动开工"), due))
                .child(body),
        )
    }
    /// Agent, folder, and the box that needs both.
    fn due_choice(&self, task: &Task, cx: &Context<Self>) -> Vec<gpui::AnyElement> {
        let pick = Some(&self.tasks.due_start).filter(|p| p.task == task.id);
        let agent = pick.and_then(|p| p.agent);
        let cwd = pick.and_then(|p| p.cwd.clone()).or_else(|| {
            (self.workspace.spaces.iter())
                .find(|s| s.id == task.space && !s.cwd.is_empty())
                .map(|s| s.cwd.clone())
        });
        let mut agents = div().flex().flex_wrap().items_center().gap(px(T::S4));
        for a in Agent::all() {
            let id = task.id.clone();
            agents = agents.child(
                button(
                    gpui::SharedString::from(format!("due-agent-{}", a.executable())),
                    a.name(),
                )
                .h(px(T::ICON_HEIGHT))
                .px(px(T::S6))
                .text_size(px(T::META))
                .when(agent == Some(a), |b| {
                    b.bg(T::color(T::accent()))
                        .text_color(T::color(T::on_accent()))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.due_pick(&id).agent = Some(a);
                    cx.notify();
                })),
            );
        }
        let folder = {
            let id = task.id.clone();
            div()
                .flex()
                .items_center()
                .gap(px(T::S8))
                .child(muted(match &cwd {
                    Some(cwd) => t!("在 {cwd}", cwd = tilde(cwd)),
                    None => t!("还没选目录").into(),
                }))
                // The Finder shows this machine's folders, not the attached one's.
                .when(!self.host.attached(), |d| {
                    d.child(link("due-folder", t!("换目录…")).on_click(cx.listener(
                        move |this, _, window, cx| this.pick_due_folder(&id, window, cx),
                    )))
                })
        };
        let ready = agent.zip(cwd).map(|(agent, cwd)| TaskStart { agent, cwd });
        let able = ready.is_some();
        let id = task.id.clone();
        let tick = tick_box("start-when-due", false, t!("到期自动开工").into())
            .when(!able, |d| d.opacity(0.5).cursor_default())
            .when_some(ready, |d, start| {
                d.on_click(cx.listener(move |this, _, _, cx| {
                    this.set_due_start(&id, Some(start.clone()), cx)
                }))
            });
        let hint = if able {
            t!("到期那天 9:00 开一个新会话；那时电脑没开着就先问你")
        } else {
            t!("先选用哪个 Agent、在哪个目录")
        };
        vec![
            agents.into_any_element(),
            folder.into_any_element(),
            tick.into_any_element(),
            muted(hint).into_any_element(),
        ]
    }
    /// What waits for a todo or came of it; a missed start brings its two answers.
    pub(in crate::workbench) fn due_start_line(
        &self,
        task: &str,
        cx: &Context<Self>,
    ) -> Option<gpui::Div> {
        let entry = self.workspace.scheduled_for(task)?;
        let line = div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(T::S6))
            .child(muted(entry.words(now())));
        if !entry.missed() {
            return Some(line);
        }
        let (yes, no) = (task.to_owned(), task.to_owned());
        Some(
            line.child(
                div()
                    .flex()
                    .gap(px(T::S6))
                    .child(solid(
                        button(
                            gpui::SharedString::from(format!("due-start-now-{task}")),
                            t!("现在开始"),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.edit(Edit::StartMissedTask { task: yes.clone() }, cx);
                        })),
                    ))
                    .child(plain(
                        button(
                            gpui::SharedString::from(format!("due-start-no-{task}")),
                            t!("不开了"),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.set_due_start(&no, None, cx);
                        })),
                    )),
            ),
        )
    }
    fn set_due_start(&mut self, task: &str, start: Option<TaskStart>, cx: &mut Context<Self>) {
        let task = task.to_owned();
        self.edit(Edit::StartTaskWhenDue { task, start }, cx);
    }
    fn due_pick(&mut self, task: &str) -> &mut DuePick {
        if self.tasks.due_start.task != task {
            self.tasks.due_start = DuePick {
                task: task.to_owned(),
                ..Default::default()
            };
        }
        &mut self.tasks.due_start
    }
    fn pick_due_folder(&mut self, task: &str, window: &mut Window, cx: &mut Context<Self>) {
        let task = task.to_owned();
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("选择").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, _, cx| {
                this.due_pick(&task).cwd = Some(dir.to_string_lossy().into_owned());
                cx.notify();
            });
        })
        .detach();
    }
    #[cfg(feature = "visual-test")]
    pub(in crate::workbench) fn visual_due_start(&mut self, scene: &str) {
        let task = "task2".to_owned();
        let day = fibo_platform::clock::local(now() + 86_400);
        let due = format!("{:04}-{:02}-{:02}", day.year, day.month, day.day);
        let mut w = self.workspace.clone();
        w.scheduled = Some(Default::default());
        let agent = Agent::all()[0];
        let with = TaskStart {
            agent,
            cwd: std::env::temp_dir().to_string_lossy().into_owned(),
        };
        w.edit(Edit::SetTaskDue {
            task: task.clone(),
            due: Some(due),
        })
        .unwrap();
        self.due_pick(&task).agent = Some(agent);
        if scene != "TodoDue" {
            w.edit(Edit::StartTaskWhenDue {
                task: task.clone(),
                start: Some(with),
            })
            .unwrap();
        }
        if scene.ends_with("Missed") {
            let all = w.scheduled.as_mut().unwrap();
            let entry = all.get_mut(&task).unwrap();
            entry.due = now() - 9_000;
            entry.step = fibo_core::model::Step::Waiting {
                hold: Some(fibo_core::model::Hold::Missed),
                again: 0,
                tried: None,
            };
        }
        self.workspace = w;
    }
}
