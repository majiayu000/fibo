//! A named automation's history uses the same host for the list and its captured output.
use super::*;
use fibo_core::protocol::{AutomationHistory, AutomationResult};

pub(super) struct OpenedRuns {
    name: String,
    history: Option<Result<AutomationHistory, String>>,
    log: Option<(String, Option<Result<String, String>>)>,
}

pub(super) fn run_query(query: &str) -> Option<&str> {
    query.strip_prefix("runs:").map(str::trim)
}

impl Workbench {
    pub(super) fn open_runs(&mut self, name: String, cx: &mut Context<Self>) {
        self.search.opened_runs = Some(OpenedRuns {
            name: name.clone(),
            history: None,
            log: None,
        });
        self.pane_changed(cx);
        let read = cx.background_spawn(self.store.send(Request::AutomationHistory {
            name: name.clone(),
            run: None,
        }));
        cx.spawn(async move |this, cx| {
            let result = match read.await {
                Ok(Reply::AutomationHistory(history)) => Ok(history),
                other => Err(run_error(other)),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(open) = &mut this.search.opened_runs
                    && open.name == name
                {
                    open.history = Some(result);
                    this.pane_changed(cx);
                }
            });
        })
        .detach();
    }

    fn open_run_log(&mut self, name: String, id: String, cx: &mut Context<Self>) {
        let Some(open) = &mut self.search.opened_runs else {
            return;
        };
        if open.name != name {
            return;
        }
        open.log = Some((id.clone(), None));
        self.pane_changed(cx);
        let request = Request::AutomationHistory {
            name: name.clone(),
            run: Some(id.clone()),
        };
        let read = cx.background_spawn(self.store.send(request));
        cx.spawn(async move |this, cx| {
            let result = match read.await {
                Ok(Reply::Text(text)) => Ok(text),
                other => Err(run_error(other)),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(open) = &mut this.search.opened_runs
                    && open.name == name
                    && let Some((shown, text)) = &mut open.log
                    && *shown == id
                {
                    *text = Some(result);
                    this.pane_changed(cx);
                }
            });
        })
        .detach();
    }

    #[cfg(feature = "visual-test")]
    pub(crate) fn visual_fixture_runs(&mut self, selected: bool, cx: &mut Context<Self>) -> bool {
        let Some(open) = &self.search.opened_runs else {
            return false;
        };
        let Some(Ok(history)) = &open.history else {
            return false;
        };
        let expected = history
            .runs
            .iter()
            .find(|r| r.result == AutomationResult::Failed);
        if selected {
            if let Some(log) = &open.log {
                return matches!(&log.1, Some(Ok(text)) if text.contains("first-failed"));
            }
            if let Some(row) = expected {
                self.open_run_log(open.name.clone(), row.id.clone(), cx);
            }
            return false;
        }
        expected.is_some()
            && history
                .runs
                .iter()
                .any(|r| r.result == AutomationResult::Success)
    }

    pub(super) fn automation_body(&self, open: &OpenedRuns, cx: &Context<Self>) -> gpui::Div {
        let name = open.name.clone();
        let header = div()
            .flex()
            .items_center()
            .gap(px(T::S8))
            .child(label(format!("{} · {name}", self.host.name())).flex_1())
            .child(
                quiet(button("refresh-runs", t!("刷新运行历史")))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_runs(name.clone(), cx))),
            );
        let body = match &open.history {
            None => div().child(label(t!("正在读取运行历史…"))),
            Some(Err(e)) => div().child(label(t!("运行历史不可读：{e}", e))),
            Some(Ok(h)) => {
                let schedule = h.schedule.as_ref().map_or_else(
                    || t!("无定期运行计划").to_owned(),
                    |s| match s.next {
                        Some(next) if next > now() => t!(
                            "下次运行约在 {seconds} 秒后",
                            seconds = next.saturating_sub(now())
                        ),
                        Some(_) => t!("计划已到运行时间").to_owned(),
                        None => t!("计划已暂停").to_owned(),
                    },
                );
                let rows = div()
                    .id("automation-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(h.runs.iter().enumerate().map(|(i, run)| {
                        let id = run.id.clone();
                        let name = h.name.clone();
                        let status = match run.result {
                            AutomationResult::Running => Status::Running.label(),
                            AutomationResult::Success => t!("成功"),
                            AutomationResult::Failed => t!("失败"),
                            AutomationResult::Stopped => t!("已停"),
                            AutomationResult::Unknown => t!("结果未知"),
                        };
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(T::S4))
                            .py(px(T::S4))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(T::S8))
                                    .child(
                                        label(format!(
                                            "{status} · {} · {}",
                                            ago(run.started, now()),
                                            run.id
                                        ))
                                        .flex_1(),
                                    )
                                    .child(
                                        quiet(button(("automation-run", i), t!("查看运行输出")))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_run_log(name.clone(), id.clone(), cx);
                                            })),
                                    ),
                            )
                            .children(run.error.as_deref().map(|e| label(e.to_owned())))
                    }));
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(T::S6))
                    .child(label(schedule))
                    .when(h.runs.is_empty(), |d| d.child(label(t!("还没有运行记录"))))
                    .child(rows)
                    .children(open.log.as_ref().map(|(id, text)| {
                        let text = match text {
                            None => t!("正在读取运行输出…").to_owned(),
                            Some(Err(e)) => t!("运行输出不可读：{e}", e),
                            Some(Ok(value)) if value.is_empty() => {
                                t!("这次运行没有输出").to_owned()
                            }
                            Some(Ok(value)) => value.clone(),
                        };
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(T::S4))
                            .child(label(id.clone()))
                            .child(
                                div()
                                    .id("automation-log")
                                    .max_h(px(T::AUTOMATION_LOG_HEIGHT))
                                    .overflow_y_scroll()
                                    .child(text),
                            )
                    }))
            }
        };
        div()
            .h(px(T::PALETTE_LIST))
            .flex()
            .flex_col()
            .gap(px(T::S8))
            .p(px(T::S12))
            .child(header)
            .child(body)
    }
}

fn run_error(reply: std::io::Result<Reply>) -> String {
    match reply {
        Ok(Reply::Error(error)) => error,
        Err(e) => e.to_string(),
        _ => t!("执行端没有返回这项记录").to_owned(),
    }
}
