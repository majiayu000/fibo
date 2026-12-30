//! 换人: who takes over as 总管, the sheet it is given, and how far it is; and the answers 总管
//! wants to give for the user. The rules and the sheet are the host's and core's
//! (`fibo_core::handover`, docs/decisions/2026-12-30-manager-handover.md); this is where the
//! user reads the sheet, and every way out of a change that does not go through.
use super::*;
use fibo_core::handover::DeskAsk;
use fibo_core::model::{AnswerAsk, Handover, HandoverStand, Manager};

/// The sheet takes this much of the column at most; its end says what to do, so it scrolls.
const SHEET_HEIGHT: f32 = 320.;

/// One picked, until it starts. From then on the host says how far it is.
pub(super) struct Changing {
    /// What the sheet and the receipt call it.
    pub(super) id: String,
    /// The terminal of the one there is; None when it is not running.
    pub(super) from: Option<String>,
    pub(super) agent: Agent,
    /// The terminal it starts in, the same for a second click: the host starts it once.
    pub(super) terminal: String,
    pub(super) step: Step,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Step {
    /// The one there is works or waits for the user: what becomes of that?
    Busy,
    /// The sheet is written once its turn ended.
    Waits,
    Reading,
    Read(Result<String, String>),
    Starting(String),
}

impl Workbench {
    /// Whether there is something to hand over and a host that can.
    fn hands_over(&self) -> bool {
        let said = match self.workspace.manager() {
            Manager::Up { session, .. } => session.is_some(),
            Manager::Down { last, .. } => last.is_some(),
            Manager::Never => false,
        };
        self.workspace.manager_desk.is_some() && said
    }
    fn manager_terminal(&self) -> Option<&str> {
        match self.workspace.manager() {
            Manager::Up { terminal, .. } => Some(&terminal.id),
            _ => None,
        }
    }
    /// The terminal in front while one takes over: the new one's, which may ask to be logged
    /// in or to trust its folder, unless the user looks at the old one.
    pub(super) fn taking_over_terminal(&self) -> Option<&str> {
        let to = self.workspace.handover()?.to.as_str();
        let runs = |t: &fibo_core::model::Terminal| {
            t.id == to && matches!(t.state, ProcessState::Starting | ProcessState::Running)
        };
        (!self.overview.manager.talk.old_in_front && self.workspace.terminals.iter().any(runs))
            .then_some(to)
    }
    /// An Agent was picked for 总管: at once when there is nothing to hand over or the host is
    /// from before handing over, else with its sheet.
    pub(super) fn pick_manager(
        &mut self,
        agent: Agent,
        replace_terminal: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !self.hands_over() {
            return self.start_manager(Some(agent), replace_terminal, cx);
        }
        if self.agent_missing(agent) {
            return self.say_not_installed(agent, cx);
        }
        let from = self.manager_terminal().map(str::to_owned);
        let busy = from.is_some() && !self.workspace.manager().idle(&self.workspace);
        let talk = &mut self.overview.manager.talk;
        (talk.again, talk.note) = (None, None);
        talk.changing = Some(Changing {
            id: short(&id()),
            from,
            agent,
            terminal: id(),
            step: Step::Busy,
        });
        if !busy {
            self.read_sheet(cx);
        }
        cx.notify();
    }
    fn read_sheet(&mut self, cx: &mut Context<Self>) {
        let Some(c) = &mut self.overview.manager.talk.changing else {
            return;
        };
        c.step = Step::Reading;
        let (terminal, ask) = (
            c.terminal.clone(),
            DeskAsk::Read {
                id: c.id.clone(),
                from: c.from.clone(),
                agent: c.agent,
            },
        );
        let read = cx.background_spawn(self.store.send(Request::ManagerDesk(ask)));
        cx.spawn(async move |this, cx| {
            let text = match read.await {
                Ok(Reply::Text(text)) => Ok(text),
                Ok(_) => Err(t!("后台没有回话").into()),
                Err(e) => Err(e.to_string()),
            };
            this.update(cx, |this, cx| {
                // Another one may have been picked meanwhile.
                if let Some(c) = &mut this.overview.manager.talk.changing
                    && c.terminal == terminal
                    && c.step == Step::Reading
                {
                    c.step = Step::Read(text);
                    cx.notify();
                }
            })
        })
        .detach();
        cx.notify();
    }
    fn start_taking_over(&mut self, cx: &mut Context<Self>) {
        let talk = &mut self.overview.manager.talk;
        let Some(c) = &mut talk.changing else {
            return;
        };
        let Step::Read(Ok(text)) = c.step.clone() else {
            return;
        };
        talk.note = None;
        c.step = Step::Starting(text.clone());
        let ask = DeskAsk::Start {
            id: c.id.clone(),
            from: c.from.clone(),
            agent: c.agent,
            text: text.clone(),
            terminal: c.terminal.clone(),
        };
        let terminal = c.terminal.clone();
        self.ask_desk(ask, cx, move |this, sent| {
            let talk = &mut this.overview.manager.talk;
            if talk
                .changing
                .as_ref()
                .is_none_or(|c| c.terminal != terminal)
            {
                return;
            }
            match sent {
                Ok(()) => (talk.changing, talk.old_in_front) = (None, false),
                Err(e) => {
                    talk.note = Some(e);
                    if let Some(c) = &mut talk.changing {
                        c.step = Step::Read(Ok(text));
                    }
                }
            }
        });
    }
    /// Sends it and takes in what the host has now; `done` hears whether it was done.
    pub(super) fn ask_desk(
        &mut self,
        ask: DeskAsk,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<(), String>) + 'static,
    ) {
        let instance = self.store.instance().map(str::to_owned);
        let sent = cx.background_spawn(self.store.send(Request::ManagerDesk(ask)));
        cx.spawn(async move |this, cx| {
            let result = sent.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(reply) => {
                        if let Reply::Workspace(w) = reply {
                            this.apply_host_workspace(instance.as_deref(), w, cx);
                        }
                        done(this, Ok(()));
                    }
                    Err(e) => done(this, Err(e.to_string())),
                }
                this.nav.pending_focus = true;
                this.sync_panes(cx);
                this.request(Request::Workspace, cx);
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
    /// A button on a handover under way or on an answer; `ends` puts the page back as it was.
    pub(super) fn settle_desk(&mut self, ask: DeskAsk, cx: &mut Context<Self>) {
        self.overview.manager.talk.note = None;
        self.ask_desk(ask, cx, |this, sent| {
            this.overview.manager.talk.note = sent.err();
        });
    }
    /// Takes the new one back, then picks again: the same one, or any.
    fn take_back(&mut self, again: Option<Agent>, cx: &mut Context<Self>) {
        let Some(h) = self.workspace.handover().cloned() else {
            return;
        };
        let talk = &mut self.overview.manager.talk;
        (talk.note, talk.after) = (None, Some(again));
        self.ask_desk(DeskAsk::Cancel { id: h.id }, cx, |this, sent| {
            if let Err(e) = sent {
                let talk = &mut this.overview.manager.talk;
                (talk.note, talk.after) = (Some(e), None);
            }
        });
    }

    /// With each workspace: a turn that was waited for ended, a change was taken back to pick
    /// again, or one goes past its time.
    pub(super) fn keep_changing(&mut self, cx: &mut Context<Self>) {
        let handover = self.workspace.handover().cloned();
        let idle = self.workspace.manager().idle(&self.workspace);
        let now_in = self.manager_terminal().map(str::to_owned);
        let talk = &mut self.overview.manager.talk;
        match &handover {
            None => talk.old_in_front = false,
            // Started here or in another window: the host says how far it is.
            Some(h) => {
                if (talk.changing.as_ref()).is_some_and(|c| !matches!(c.step, Step::Starting(_))) {
                    talk.changing = None;
                }
                if talk.awaited.as_ref() != Some(&(h.id.clone(), h.until)) {
                    talk.awaited = Some((h.id.clone(), h.until));
                    let left = h.until.saturating_sub(now()) + 1;
                    let timer = cx
                        .background_executor()
                        .timer(std::time::Duration::from_secs(left));
                    cx.spawn(async move |this, cx| {
                        timer.await;
                        this.update(cx, |_, cx| cx.notify())
                    })
                    .detach();
                }
            }
        }
        if handover.is_none()
            && let Some(again) = talk.after.take()
        {
            match again {
                Some(agent) => self.pick_manager(agent, now_in.clone(), cx),
                None => talk.again = now_in.clone(),
            }
        }
        let talk = &mut self.overview.manager.talk;
        let Some(c) = &mut talk.changing else {
            return;
        };
        // Somebody else changed it, or it ended: what was picked was about another one.
        if c.from != now_in && !matches!(c.step, Step::Starting(_)) {
            talk.changing = None;
        } else if c.step == Step::Waits && idle {
            self.read_sheet(cx);
        }
    }
    /// Whether 总管's page has something only the user can settle.
    pub(super) fn desk_needs_you(&self) -> bool {
        (self.workspace.handover()).is_some_and(|h| h.stand(&self.workspace, now()).needs_you())
            || self.workspace.manager_answers().next().is_some()
    }

    pub(super) fn desk_view(&self, cx: &Context<Self>) -> Vec<gpui::AnyElement> {
        let talk = &self.overview.manager.talk;
        let mut out: Vec<gpui::AnyElement> = vec![];
        if !self.linked_manager() {
            if let Some(h) = self.workspace.handover() {
                out.push(self.handover_view(h, cx).into_any_element());
            } else if let Some(c) = &talk.changing {
                out.push(self.changing_view(c, cx).into_any_element());
            } else if talk.again.is_none() {
                out.extend(self.limit_view(cx).map(IntoElement::into_any_element));
            }
        }
        out.extend((self.workspace.manager_answers()).map(|a| self.answer_view(a, cx)));
        out
    }
    fn small_button(&self, id: &'static str, text: String) -> gpui::Stateful<gpui::Div> {
        crate::workbench::forms::plain(button(id, text)).debug_selector(move || id.into())
    }
    fn not_changing(&self, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        self.small_button("manager-change-no", t!("不换").into())
            .on_click(cx.listener(|this, _, _, cx| {
                let talk = &mut this.overview.manager.talk;
                (talk.changing, talk.note) = (None, None);
                cx.notify();
            }))
    }

    /// Before it starts: what the old one is in the middle of, then the sheet.
    fn changing_view(&self, c: &Changing, cx: &Context<Self>) -> gpui::Div {
        let old = (self.workspace.manager().agent())
            .map_or(t!("总管").to_owned(), |a| self.host.agent_name(a));
        let new = self.host.agent_name(c.agent);
        let row = || div().flex().flex_wrap().items_center().gap(px(T::S6));
        let now_button = |id: &'static str, text: &'static str| {
            self.small_button(id, text.into())
                .on_click(cx.listener(|this, _, _, cx| this.read_sheet(cx)))
        };
        match &c.step {
            Step::Busy => {
                let waits = self.manager_status().is_some_and(|s| s == Status::Waiting);
                let words = match waits {
                    true => t!("{old} 有一件事要你答。现在换，这件事就作废了。", old),
                    false => t!(
                        "{old} 正在做事。等它说完再换，还是现在就换？现在换会打断它手上这一轮。",
                        old
                    ),
                };
                let first = match waits {
                    true => self
                        .small_button("manager-change-look", t!("先去回答").into())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.overview.manager.talk.changing = None;
                            this.focus_manager(window, cx);
                            cx.notify();
                        })),
                    false => self
                        .small_button("manager-change-wait", t!("等它说完").into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(c) = &mut this.overview.manager.talk.changing {
                                c.step = Step::Waits;
                            }
                            // It may have ended while the question was up.
                            this.keep_changing(cx);
                            cx.notify();
                        })),
                };
                panel(words).child(
                    row()
                        .child(first)
                        .child(now_button("manager-change-now", t!("现在就换")))
                        .child(self.not_changing(cx)),
                )
            }
            Step::Waits => panel(t!("等 {old} 说完，交接单就给你看。", old)).child(
                row()
                    .child(now_button("manager-change-now", t!("现在就换")))
                    .child(self.not_changing(cx)),
            ),
            Step::Reading => {
                panel(t!("正在写给 {new} 的交接单…", new)).child(row().child(self.not_changing(cx)))
            }
            Step::Read(Err(e)) => panel(t!("交接单没写出来：{e}", e)).child(
                row()
                    .child(now_button("manager-change-now", t!("再试")))
                    .child(self.not_changing(cx)),
            ),
            Step::Starting(_) => panel(t!("正在打开 {new}…", new)),
            Step::Read(Ok(text)) => {
                let words = match &c.from {
                    Some(_) => t!(
                        "这是要给 {new} 的交接单。{old} 先留着，{new} 核对完才换过去。",
                        new,
                        old
                    ),
                    None => t!("这是要给 {new} 的交接单。", new),
                };
                let copied = text.clone();
                panel(words)
                    .child(
                        div()
                            .id("manager-sheet")
                            .debug_selector(|| "manager-sheet".into())
                            .max_h(px(SHEET_HEIGHT))
                            .overflow_y_scroll()
                            .p(px(T::S10))
                            .rounded(px(T::SEGMENT_RADIUS))
                            .bg(T::color(T::popover()))
                            .text_size(px(T::BODY_SIZE))
                            .line_height(gpui::relative(1.5))
                            .text_color(T::color(T::body()))
                            .child(readable(text)),
                    )
                    .child(
                        row()
                            .child(
                                solid(button("manager-change-go", t!("交给 {new}", new)))
                                    .debug_selector(|| "manager-change-go".into())
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.start_taking_over(cx)),
                                    ),
                            )
                            .child(
                                self.small_button(
                                    "manager-change-copy",
                                    self.copy_label("manager-change-copy", t!("复制")).into(),
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.copy_text("manager-change-copy", copied.clone(), cx)
                                    },
                                )),
                            )
                            .child(self.not_changing(cx)),
                    )
            }
        }
    }

    /// While it takes over: how far it is, and every way out.
    fn handover_view(&self, h: &Handover, cx: &Context<Self>) -> gpui::Div {
        let new = self.host.agent_name(h.agent);
        let old = (self.workspace.manager().agent())
            .map_or(t!("原来的总管").to_owned(), |a| {
                self.host.agent_name(a)
            });
        let stand = h.stand(&self.workspace, now());
        let titles = |ids: &[String]| {
            let titles: Vec<_> = (ids.iter())
                .filter_map(|id| self.workspace.tasks.iter().find(|t| t.id == *id))
                .map(|t| t!("「{n}」", n = t.title))
                .collect();
            titles.join("")
        };
        // It cannot check anything before the user logs it in or trusts its folder.
        let asks = self.store.recognition().asks_first(&h.to)
            || (self.workspace.current_agent(&h.to))
                .is_some_and(|s| fibo_core::status::of(&self.workspace, s, now()).blocked());
        let words = match &stand {
            HandoverStand::Ended(Some(127)) => {
                t!("没找到 {new} 的命令，没换成。{old} 还在位。", new, old)
            }
            HandoverStand::Ended(_) => {
                t!("{new} 还没核对完就退出了，没换成。{old} 还在位。", new, old)
            }
            _ if asks => t!(
                "{new} 在等你：到下面它的画面里答一下，它才能核对。{old} 还在位。",
                new,
                old
            ),
            HandoverStand::Checking => t!(
                "{new} 正在核对手上的事，对上了就换过去。{old} 还在位。",
                new,
                old
            ),
            HandoverStand::Again(left) => t!(
                "{new} 漏了{left}，正在重新核对。{old} 还在位。",
                new,
                left = titles(left),
                old
            ),
            HandoverStand::Wrong(left) => t!(
                "{new} 核对了两次，还是漏了{left}。{old} 还在位，换不换你定。",
                new,
                left = titles(left),
                old
            ),
            HandoverStand::Late => t!(
                "{new} 核对了 {n} 分钟还没完。{old} 还在位。",
                new,
                n = now().saturating_sub(h.at) / 60,
                old
            ),
        };
        let ended = matches!(stand, HandoverStand::Ended(_));
        let id = h.id.clone();
        let agent = h.agent;
        let send = |place: &'static str, text: &'static str, ask: DeskAsk| {
            self.small_button(place, text.into())
                .on_click(cx.listener(move |this, _, _, cx| this.settle_desk(ask.clone(), cx)))
        };
        let look = match self.overview.manager.talk.old_in_front {
            true => t!("看 {new} 的画面", new),
            false => t!("看 {old} 的画面", old),
        };
        panel(words).child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(T::S6))
                .when(ended, |d| {
                    d.child(
                        self.small_button("manager-change-retry", t!("再试").into())
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.take_back(Some(agent), cx)),
                            ),
                    )
                    .child(
                        self.small_button("manager-change-other", t!("换别家").into())
                            .on_click(cx.listener(|this, _, _, cx| this.take_back(None, cx))),
                    )
                })
                .when(!ended, |d| {
                    d.child(
                        self.small_button("manager-change-side", look)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let talk = &mut this.overview.manager.talk;
                                talk.old_in_front = !talk.old_in_front;
                                this.nav.pending_focus = true;
                                this.sync_panes(cx);
                                cx.notify();
                            })),
                    )
                })
                .when(stand == HandoverStand::Late, |d| {
                    let ask = DeskAsk::Wait { id: id.clone() };
                    d.child(send("manager-change-longer", t!("再等 2 分钟"), ask))
                })
                .when(
                    matches!(stand, HandoverStand::Late | HandoverStand::Wrong(_)),
                    |d| {
                        let ask = DeskAsk::Force { id: id.clone() };
                        d.child(send("manager-change-force", t!("仍然换"), ask))
                    },
                )
                .child(send(
                    "manager-change-cancel",
                    t!("不换"),
                    DeskAsk::Cancel { id: id.clone() },
                )),
        )
    }

    /// 总管 stands at its usage limit: it says nothing more until then, unless another goes on.
    fn limit_view(&self, cx: &Context<Self>) -> Option<gpui::Div> {
        let Manager::Up {
            terminal,
            session: Some(s),
        } = self.workspace.manager()
        else {
            return None;
        };
        self.workspace.manager_desk.as_ref()?;
        let at = fibo_core::quota_limit::renews_at(self.workspace.content.get(&s.id)?)?;
        let old = self.host.agent_name(s.runtime);
        let terminal = terminal.id.clone();
        let words = match at > now() {
            true => t!(
                "{old} 的额度用完了，{time} 恢复。等它，或者换一家接着当总管。",
                old,
                time = fibo_core::time::clock(at)
            ),
            false => t!(
                "{old} 的额度该恢复了，跟它说一句就能接着做；也可以换一家。",
                old
            ),
        };
        Some(
            panel(words).child(
                div().flex().child(
                    self.small_button("manager-limit-change", t!("换人").into())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.overview.manager.talk.again = Some(terminal.clone());
                            cx.notify();
                        })),
                ),
            ),
        )
    }

    fn answer_view(&self, ask: &AnswerAsk, cx: &Context<Self>) -> gpui::AnyElement {
        let who = (self.workspace.current_agent(&ask.terminal))
            .map_or(String::new(), |s| self.workspace.session_title(s));
        let line = |name: String, text: &str| {
            div()
                .flex()
                .items_start()
                .gap(px(T::S8))
                .child(label(name).flex_shrink_0().text_color(T::color(T::muted())))
                .child(div().min_w_0().child(text.to_owned()))
        };
        let settle = |place: &'static str, send: bool| {
            let ask = DeskAsk::Answer {
                ask: ask.id.clone(),
                send,
            };
            (
                place,
                cx.listener(
                    move |this: &mut Self,
                          _: &gpui::ClickEvent,
                          _: &mut Window,
                          cx: &mut Context<Self>| {
                        this.settle_desk(ask.clone(), cx)
                    },
                ),
            )
        };
        let (yes, send) = settle("manager-answer-yes", true);
        let (no, refuse) = settle("manager-answer-no", false);
        panel(t!("总管要替你回答「{who}」，准吗？", who))
            .debug_selector(|| "manager-answer".into())
            .child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "manager-answer-{}",
                        ask.id
                    )))
                    .max_h(px(T::MANAGER_QUESTION_MAX_HEIGHT))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(T::S4))
                    .text_size(px(T::BODY_SIZE))
                    .text_color(T::color(T::body()))
                    .child(line(t!("它问").into(), &ask.question))
                    .child(line(t!("要回").into(), &ask.text)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(T::S6))
                    .child(
                        solid(button(
                            gpui::SharedString::from(format!("{yes}-{}", ask.id)),
                            t!("准，发过去"),
                        ))
                        .debug_selector(move || yes.into())
                        .on_click(send),
                    )
                    .child(
                        crate::workbench::forms::plain(button(
                            gpui::SharedString::from(format!("{no}-{}", ask.id)),
                            t!("不准"),
                        ))
                        .debug_selector(move || no.into())
                        .on_click(refuse),
                    ),
            )
            .into_any_element()
    }
}

/// The sheet without the tag round it, which only tells its reader whose words it is.
fn readable(sheet: &str) -> String {
    (sheet.lines())
        .filter(|line| !line.starts_with("<fibo ") && *line != "</fibo>")
        .collect::<Vec<_>>()
        .join("\n")
}

/// An Agent copies it from its sheet into its receipt: short, and another one for each change
/// (`id` opens with the process and the time, alike for all of them).
fn short(id: &str) -> String {
    use std::hash::{BuildHasher, RandomState};
    format!("{:06x}", RandomState::new().hash_one(id) & 0xff_ffff)
}

/// A line over the conversation, with what can be done about it under it.
fn panel(words: String) -> gpui::Div {
    div()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(T::S8))
        .px(px(T::S12))
        .py(px(T::S10))
        .border_b(px(T::BORDER_WIDTH))
        .border_color(T::color(T::border()))
        .child(label(words).text_color(T::color(T::body())))
}
