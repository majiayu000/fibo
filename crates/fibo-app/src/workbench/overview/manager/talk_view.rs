//! The conversation's column: what it is doing, its terminal, and what stands there while it
//! has none.
use super::*;
use fibo_core::model::Manager;

/// Words in the middle of the column.
const WORDS: f32 = 380.;

impl Workbench {
    pub(super) fn talk_view(&self, alone: bool, cx: &Context<Self>) -> gpui::Div {
        let talk = &self.overview.manager.talk;
        let terminal = self.talk_terminal();
        let pane = terminal.and_then(|id| self.layout.panes.get(id));
        div()
            .h_full()
            .flex()
            .flex_col()
            .bg(T::surface(T::pane()))
            .when(!alone, |d| {
                d.border_l(px(T::BORDER_WIDTH))
                    .border_color(T::color(T::border()))
            })
            .child(self.talk_bar(alone, cx))
            .children(self.answer_context(cx))
            .children(self.desk_view(cx))
            .when_some(
                terminal.filter(|id| talk.again.as_deref() == Some(*id)),
                |d, id| d.child(self.talk_again(id, cx)),
            )
            .children(talk.note.clone().map(|note| {
                label(t!("没能开始：{note}", note))
                    .px(px(T::S12))
                    .py(px(T::S6))
                    .text_color(Tone::Danger.ink())
            }))
            .child(
                div()
                    .debug_selector(|| "manager-talk".into())
                    .flex_1()
                    .min_h_0()
                    .map(|d| match pane {
                        Some(pane) => d.pl(px(T::S4)).child(pane.clone()),
                        None => d.child(self.talk_absent(cx)),
                    }),
            )
    }

    fn answer_context(&self, cx: &Context<Self>) -> Option<gpui::Div> {
        let (task, name) = self.overview.manager.talk.answering.as_ref()?;
        let title = &self.workspace.tasks.iter().find(|t| t.id == *task)?.title;
        let step = self
            .workspace
            .steps(task)
            .iter()
            .find(|s| s.name == *name)?;
        let StepMark::Asks(question) = &step.mark else {
            return None;
        };
        let Manager::Up {
            session: Some(session),
            ..
        } = self.workspace.manager()
        else {
            return None;
        };
        if step.from.as_ref() != Some(&session.id) {
            return None;
        }
        let reference = t!("关于「{title}」的「{name}」，我的回答是", title, name);
        Some(
            div()
                .debug_selector(|| "manager-reply-context".into())
                .flex()
                .flex_col()
                .flex_shrink_0()
                .p(px(T::S12))
                .gap(px(T::S6))
                .bg(T::color(T::raised()))
                .text_size(px(T::BODY_SIZE))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(t!("正在回答「{name}」", name)),
                )
                .child(
                    div()
                        .id("manager-question-text")
                        .max_h(px(T::MANAGER_QUESTION_MAX_HEIGHT))
                        .overflow_y_scroll()
                        .child(
                            div()
                                .text_color(T::color(T::secondary()))
                                .child(title.clone()),
                        )
                        .child(div().child(question.clone())),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(T::S6))
                        .child(
                            button("manager-insert", t!("带入题目"))
                                .debug_selector(|| "manager-insert".into())
                                .tooltip(diagnostics::tip(vec![
                                    t!("只把任务和步骤名放入输入框，按回车才发送").into(),
                                ]))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some(pane) = this
                                        .talk_terminal()
                                        .and_then(|id| this.layout.panes.get(id))
                                        .cloned()
                                    {
                                        pane.update(cx, |p, cx| {
                                            p.place_text(reference.clone(), cx)
                                        });
                                        this.focus_manager(window, cx);
                                    }
                                })),
                        )
                        .child(
                            button("manager-stop-reply", t!("收起")).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.overview.manager.talk.answering = None;
                                    cx.notify();
                                },
                            )),
                        ),
                ),
        )
    }

    fn talk_bar(&self, alone: bool, cx: &Context<Self>) -> gpui::Div {
        let manager = self.workspace.manager();
        let status = self.manager_status();
        let agent = manager.agent();
        // What a list calls 等你验收 is an answer to read here, with nothing to accept.
        let said = status.filter(|s| s.blocked() || s.moving());
        let up = match manager {
            _ if self.linked_manager() || self.workspace.handover().is_some() => None,
            Manager::Up { terminal, .. } => Some(terminal.id.clone()),
            _ => None,
        };
        let small = |id: &'static str, text: &'static str| {
            button(id, text)
                .debug_selector(move || id.into())
                .h(px(T::SEGMENT_HEIGHT))
                .px(px(T::S6))
                .text_color(T::color(T::secondary()))
        };
        div()
            .h(px(T::ROW + T::S8))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(T::S8))
            .px(px(T::S12))
            .border_b(px(T::BORDER_WIDTH))
            .border_color(T::color(T::border()))
            .children(
                agent.map(|a| crate::workbench::board::agent_mark(a, T::color(T::secondary()))),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(T::MONO_SIZE))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(T::color(T::primary()))
                    .child(
                        self.workspace
                            .tabs
                            .iter()
                            .rev()
                            .find(|tab| tab.space == MANAGER_SPACE && self.linked_manager())
                            .map(|tab| self.tab_name(tab, cx))
                            .unwrap_or_else(|| t!("总管").to_owned()),
                    ),
            )
            .children(said.map(|s| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(T::S4))
                    .child(dot(s))
                    .child(label(s.label()).text_color(s.colors().1))
            }))
            .child(div().flex_1())
            .when_some(up, |d, terminal| {
                d.child(
                    small("manager-again", t!("换人"))
                        .tooltip(diagnostics::tip(vec![
                            t!("换一家接着当总管，或者同一家开个新对话").into(),
                        ]))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let talk = &mut this.overview.manager.talk;
                            talk.again =
                                (talk.again.as_ref() != Some(&terminal)).then(|| terminal.clone());
                            talk.changing = None;
                            cx.notify();
                        })),
                )
            })
            .children(self.manager_rules(cx).map(|path| {
                small("manager-rules", t!("我的规则"))
                    .tooltip(diagnostics::tip(vec![
                        t!("写给总管的规矩，它每次开始都会读；改完开个新对话就生效").into(),
                    ]))
                    .on_click(move |_, _, cx| cx.open_with_system(&path))
            }))
            .child(
                small(
                    "manager-hide",
                    if alone { t!("看进度") } else { t!("收起") },
                )
                .on_click(cx.listener(|this, _, _, cx| this.hide_talk(true, cx))),
            )
    }
    /// The user's own rules, once the folder is there; None in a window on another computer,
    /// which has the file.
    fn manager_rules(&self, _: &Context<Self>) -> Option<std::path::PathBuf> {
        if self.host.attached() || self.linked_manager() {
            return None;
        }
        let folder = self.workspace.manager_folder()?;
        Some(std::path::Path::new(folder).join(fibo_core::model::MANAGER_RULES))
    }

    /// Every Agent it can be, the one used before first. One not installed says so when
    /// pressed.
    fn talk_agents(
        &self,
        offered: impl Iterator<Item = Agent>,
        replace_terminal: Option<&str>,
        cx: &Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let same = self.workspace.manager().agent();
        offered
            .map(|a| (a, !self.agent_missing(a)))
            .map(|(agent, here)| {
                let ink = T::color(if here { T::link() } else { T::muted() });
                let name = self.host.agent_name(agent);
                let mark = crate::workbench::board::agent_mark_in(agent, &name, ink, T::SMALL);
                let name = match replace_terminal {
                    _ if !here => t!("{name}（没装）", name),
                    Some(_) if same == Some(agent) => t!("{name} 开新对话", name),
                    // Said where it is chosen: whether it can is not known yet.
                    Some(_) if !agent.spec().is_some_and(|s| s.took_over) => {
                        t!("{name}（没试过）", name)
                    }
                    _ => name,
                };
                let place = format!("manager-with-{}", self.host.agent_executable(agent));
                let replace_terminal = replace_terminal.map(str::to_owned);
                crate::workbench::render::marked_button(place.clone(), name, Some(mark))
                    .debug_selector(move || place)
                    .px(px(T::S4))
                    .text_color(ink)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pick_manager(agent, replace_terminal.clone(), cx)
                    }))
                    .into_any_element()
            })
            .collect()
    }
    /// The Agents this computer has, `first` before the others. With none of them here it is
    /// every one Fibo knows, each marked so: one just installed is found when picked.
    fn talk_choices(&self, first: Agent) -> Vec<Agent> {
        let (here, missing): (Vec<Agent>, Vec<Agent>) = std::iter::once(first)
            .chain(self.host.agents().into_iter().filter(|a| *a != first))
            .partition(|a| !self.agent_missing(*a));
        if here.is_empty() { missing } else { here }
    }
    /// 换人, before one takes the place of the one there is.
    fn talk_again(&self, terminal: &str, cx: &Context<Self>) -> gpui::Div {
        let manager = self.workspace.manager();
        let agent = match manager {
            Manager::Up {
                session: Some(s), ..
            } => s.runtime,
            _ => self.workspace.settings.default_agent,
        };
        let words = match manager.idle(&self.workspace) {
            _ if self.workspace.manager_desk.is_some() => {
                t!("换谁接着当总管？进度、待办和你的规矩都跟着走，交接单先给你看。")
            }
            true => t!("现在这个对话会结束，记下的步骤都还在。用谁开始新的："),
            false => t!("它正在做事，开新对话会打断它；记下的步骤都还在。用谁开始新的："),
        };
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(T::S6))
            .px(px(T::S12))
            .py(px(T::S10))
            .border_b(px(T::BORDER_WIDTH))
            .border_color(T::color(T::border()))
            .child(label(words).text_color(T::color(T::body())))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(T::S6))
                    .children(self.talk_agents(
                        self.talk_choices(agent).into_iter(),
                        Some(terminal),
                        cx,
                    ))
                    .child(
                        button("manager-again-no", t!("取消"))
                            .text_color(T::color(T::secondary()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.overview.manager.talk.again = None;
                                cx.notify();
                            })),
                    ),
            )
    }

    /// No terminal to show: it is on its way, was never started, or ended.
    fn talk_absent(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let middle = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(T::S16))
            .px(px(T::S20))
            .text_size(px(T::CARD_TITLE))
            .line_height(gpui::relative(1.6))
            .text_color(T::color(T::secondary()));
        let words = |text: String| div().max_w(px(WORDS)).child(text);
        if self.overview.manager.talk.starting.is_some() {
            return middle.child(t!("正在开始…")).into_any_element();
        }
        if self.linked_manager() {
            return middle
                .child(words(
                    t!("值守总管暂时离线，恢复连接后可继续原对话。").to_owned(),
                ))
                .into_any_element();
        }
        let first = self.workspace.settings.default_agent;
        match self.workspace.manager() {
            Manager::Up { .. } => middle.into_any_element(),
            Manager::Never => self.talk_first(middle, first, cx).into_any_element(),
            Manager::Down {
                lost,
                exit,
                agent,
                last,
            } => {
                let agent = agent.unwrap_or(first);
                let why = match exit {
                    _ if lost => t!("后台重启过，它跟着停了。").to_owned(),
                    Some(127) => t!(
                        "没找到 {name} 的命令，装好后再开始。",
                        name = self.host.agent_name(agent)
                    ),
                    Some(code) if code != 0 => t!("它退出了，退出码 {code}。", code),
                    _ => t!("对话结束了，记下的步骤都还在。").to_owned(),
                };
                middle
                    .child(words(why))
                    .when(last.is_some(), |d| {
                        d.child(
                            solid(button("manager-resume", t!("接着上次的对话")))
                                .debug_selector(|| "manager-resume".into())
                                .on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.start_manager(None, None, cx)
                                    }),
                                ),
                        )
                    })
                    .child(label(t!("开新对话，用：")))
                    .child(self.talk_picks(self.talk_choices(agent).into_iter(), cx))
                    .into_any_element()
            }
        }
    }
    fn talk_picks(&self, offered: impl Iterator<Item = Agent>, cx: &Context<Self>) -> gpui::Div {
        div()
            .max_w(px(WORDS))
            .flex()
            .flex_wrap()
            .justify_center()
            .gap(px(T::S6))
            .children(self.talk_agents(offered, None, cx))
    }
    /// The first time: what it is for, what to say to it, and who it is to be.
    fn talk_first(&self, middle: gpui::Div, first: Agent, cx: &Context<Self>) -> gpui::Div {
        let examples = [
            t!("把登录页的报错修了，修完找另一个人审一遍"),
            t!("昨天那几件事到哪了？"),
            t!("支付那件先停下，等我定价格"),
        ];
        // The Agent of choice when it is here, else one that is.
        let mut choices = self.talk_choices(first).into_iter();
        let first = choices.next().unwrap_or(first);
        let others = choices.len() > 0;
        middle
            .child(
                div()
                    .max_w(px(WORDS))
                    .flex()
                    .flex_col()
                    .gap(px(T::S6))
                    .child(
                        div()
                            .text_size(px(T::TITLE))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(T::color(T::primary()))
                            .child(t!("有事交给总管")),
                    )
                    .child(t!(
                        "你说要什么，它派给别的 Agent 去做，盯到有结果再告诉你。每件事分成几步、谁在做、卡在哪，都列在这一页。"
                    )),
            )
            .child(
                div()
                    .w_full()
                    .max_w(px(WORDS))
                    .flex()
                    .flex_col()
                    .gap(px(T::S4))
                    .child(label(t!("比如跟它说：")))
                    .children(examples.map(|e| {
                        div()
                            .px(px(T::S10))
                            .py(px(T::S6))
                            .rounded(px(T::SEGMENT_RADIUS))
                            .bg(T::color(T::popover()))
                            .text_color(T::color(T::body()))
                            .child(e)
                    })),
            )
            .map(|d| match self.agent_missing(first) {
                true => (d.child(label(t!("这台电脑上还没有能用的 CLI。装好一个，再点它："))))
                    .child(self.talk_picks(std::iter::once(first).chain(choices), cx)),
                false => d
                    .child(
                        solid(button(
                            "manager-start",
                            t!("用 {name} 开始", name = self.host.agent_name(first)),
                        ))
                        .debug_selector(|| "manager-start".into())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.start_manager(Some(first), None, cx);
                        })),
                    )
                    .when(others, |d| {
                        d.child(label(t!("或者用："))).child(self.talk_picks(choices, cx))
                    }),
            })
    }
}
