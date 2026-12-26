//! 到期自动开工 in a todo's detail: which Agent, in which folder, then the box. What may be
//! ticked and every word come from core (`model/scheduled_start.rs`); the host starts it.
//! A start missed while the machine was off is a question here and on the board's card.
use super::super::forms::{plain, solid};
use super::super::hooks::tick_box;
use super::super::remote_folder::FolderTarget;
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
        let offer = self.workspace.shown_start_offer(&task.id, at);
        if entry.is_none() && offer.is_none() {
            return None;
        }
        let due = match (self.host.attached(), waiting) {
            (false, _) => self.workspace.task_due(&task.id).map(|d| due_label(d, at)),
            (true, false) => self
                .workspace
                .remote_start_time(&task.id, &self.host.name()),
            // The scheduled line already gives the date, time and host.
            (true, true) => None,
        };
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
            .children(start.map(|s| muted(t!("在 {cwd}", cwd = home_relative(&self.host, &s.cwd)))))
        } else {
            body.children(self.due_start_line(&task.id, cx))
                .when_some(offer, |d, _| d.children(self.due_choice(task, cx)))
        };
        Some(
            panel()
                .child(panel_head(t!("到期自动开工"), due.unwrap_or_default()))
                .child(body),
        )
    }
    /// Agent, folder, and the box that needs both.
    fn due_choice(&self, task: &Task, cx: &Context<Self>) -> Vec<gpui::AnyElement> {
        let pick = Some(&self.tasks.due_start).filter(|p| p.task == task.id);
        let agent = pick
            .and_then(|p| p.agent)
            .filter(|a| self.host.has_agent(*a));
        let cwd = pick.and_then(|p| p.cwd.clone()).or_else(|| {
            (self.workspace.spaces.iter())
                .find(|s| s.id == task.space && !s.cwd.is_empty())
                .map(|s| s.cwd.clone())
        });
        let mut agents = div().flex().flex_wrap().items_center().gap(px(T::S4));
        for a in self.host.agents() {
            let id = task.id.clone();
            agents = agents.child(
                button(
                    gpui::SharedString::from(format!(
                        "due-agent-{}",
                        self.host.agent_executable(a)
                    )),
                    self.host.agent_name(a),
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
                    Some(cwd) => t!("在 {cwd}", cwd = home_relative(&self.host, cwd)),
                    None => t!("还没选目录").into(),
                }))
                .child(link("due-folder", t!("换目录…")).on_click(cx.listener(
                    move |this, event: &gpui::ClickEvent, window, cx| {
                        this.pick_due_folder(&id, event.position(), window, cx)
                    },
                )))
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
        let host_time = if self.host.attached() && entry.waiting() {
            self.workspace.remote_start_time(task, &self.host.name())
        } else {
            None
        };
        let line = div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(T::S6))
            .child(muted(
                entry.start_words(now(), host_time, |a| self.host.agent_name(a))?,
            ));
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
    pub(in crate::workbench) fn set_due_folder(&mut self, task: &str, cwd: String) {
        // The user may have left the detail while the picker was open.
        if self.nav.task_detail.as_deref() == Some(task) {
            self.due_pick(task).cwd = Some(cwd);
        }
    }
    fn pick_due_folder(
        &mut self,
        task: &str,
        at: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = task.to_owned();
        if self.host.attached() {
            self.begin_folder_field(FolderTarget::DueTask(task), Some(at), window, cx);
            return;
        }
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
                this.set_due_folder(&task, dir.to_string_lossy().into_owned());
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
        w.project_due_start_times();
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

#[cfg(test)]
mod tests {
    #[cfg(feature = "visual-test")]
    #[gpui::test]
    fn the_attached_due_panel_follows_the_hosts_deadline(cx: &mut gpui::TestAppContext) {
        use super::*;
        use crate::attach::{Host, as_far};
        use crate::workbench::tests::{bench, fixture};

        let cx = cx.add_empty_window();
        let mut workspace = fixture();
        workspace.scheduled = Some(Default::default());
        let task = fibo_core::sample::every_state().tasks.remove(0);
        workspace.tasks.push(task.clone());
        let today = fibo_platform::clock::local(now());
        let day = format!("{:04}-{:02}-{:02}", today.year, today.month, today.day);
        workspace.task_logs.entry(task.id.clone()).or_default().due = Some(day.clone());
        let view = bench(cx, "far", workspace);
        view.update(cx, |w, cx| {
            let socket = w.store.socket().join("workbench.sock");
            w.host = as_far(&socket, || Host::of(&socket));
            assert!(w.due_panel(&task, cx).is_none(), "no host time yet");
            w.workspace
                .due_start_times
                .insert(day.clone(), now() + 3600);
            assert!(w.due_panel(&task, cx).is_some());
            w.workspace.due_start_times.insert(day, now() - 3600);
            assert!(w.due_panel(&task, cx).is_none());
        });
    }

    #[cfg(feature = "visual-test")]
    #[gpui::test]
    fn a_remote_due_folder_only_changes_the_open_todo(cx: &mut gpui::TestAppContext) {
        use super::*;
        use crate::attach::{Host, as_far};
        use crate::workbench::tests::{bench, fixture};

        let cx = cx.add_empty_window();
        for embedded in [false, true] {
            let mut workspace = fixture();
            workspace.spaces[0].cwd.clear();
            for id in ["first", "second"] {
                workspace.tasks.push(Task {
                    id: id.into(),
                    space: "space".into(),
                    title: id.into(),
                    description: String::new(),
                    acceptance: vec![],
                    agent: Agent::Codex,
                });
            }
            let view = bench(cx, "far", workspace);
            view.update_in(cx, |w, window, cx| {
                let socket = w.store.socket().join("workbench.sock");
                w.host = as_far(&socket, || Host::of(&socket));
                w.hosts.embedded = embedded;
                w.store.begin_busy(None);
                w.nav.task_detail = Some("first".into());
                w.due_pick("first").agent = Some(Agent::Codex);
                let at = gpui::Point::default();
                w.pick_due_folder("first", at, window, cx);
                assert!(w.folder_popup(cx).is_some());
                w.folder_chosen("/there/project", cx);
                assert_eq!(w.tasks.due_start.agent, Some(Agent::Codex));
                assert_eq!(w.tasks.due_start.cwd.as_deref(), Some("/there/project"));

                w.pick_due_folder("first", at, window, cx);
                w.nav.task_detail = Some("second".into());
                w.due_pick("second").agent = Some(Agent::Claude);
                w.settle_space_editor(window, cx);
                assert!(w.layout.folder_field.is_none());
                w.set_due_folder("first", "/there/late".into());
                assert_eq!(w.tasks.due_start.task, "second");
                assert_eq!(w.tasks.due_start.agent, Some(Agent::Claude));
                assert!(w.tasks.due_start.cwd.is_none());
                assert!(w.workspace.spaces[0].cwd.is_empty());
                w.end_busy();
                assert!(w.store.next_queued().is_none(), "picked, not ticked");
            });
        }
    }
}
