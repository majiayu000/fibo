//! The middle of the page: the conversation, and what stands over the box when 总管 itself
//! cannot go on: it has to be let do something, its limit is used up, or it is not running.
//! Each says what happened and what to do about it; the questions of its todos wait, folded
//! into a line, until then.
use super::*;

const BOTTOM: f32 = 10.;
const BETWEEN: f32 = 8.;
/// The first words of the page, on the left of the box.
const FIRST_TITLE: f32 = 26.;
const COMMAND_MOST: f32 = 120.;

impl Workbench {
    /// Nobody was ever 总管 here, and nothing was said yet.
    pub(super) fn talk_first(&self) -> bool {
        let talk = &self.overview.manager.talk;
        matches!(self.workspace.manager(), Manager::Never)
            && talk.starting.is_none()
            && !talk.spoken
            && !self.linked_manager()
    }
    /// It is another computer's, and that one does not answer.
    pub(super) fn linked_offline(&self) -> bool {
        self.linked_manager() && !matches!(self.workspace.manager(), Manager::Up { .. })
    }

    pub(super) fn talk_column(
        &self,
        flows: &[Flow],
        asks: &[ask::Ask],
        at: u64,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let column = div()
            .debug_selector(|| "manager-talk".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col();
        if !self.has_manager() {
            return column.child(self.talk_old_host());
        }
        if let Some(pane) = (self.talk_terminal()).and_then(|id| self.layout.panes.get(id)) {
            return column
                .children(
                    self.talk_confirm(cx)
                        .map(|c| div().px(px(SIDE)).pb(px(BETWEEN)).child(c)),
                )
                .child(
                    div()
                        .debug_selector(|| "manager-pane".into())
                        .flex_1()
                        .min_h_0()
                        .pl(px(T::S12))
                        .child(pane.clone()),
                );
        }
        if self.talk_first() {
            // Steps can be here before it ever was, written by other Agents.
            let over =
                (self.item_dock(flows, at, cx)).or_else(|| self.ask_dock(asks, false, at, cx));
            return column.justify_center().child(
                self.middle(
                    [Some(self.talk_intro(cx)), over, Some(self.compose_box(cx))]
                        .into_iter()
                        .flatten()
                        .collect(),
                ),
            );
        }
        let notice = (self.talk_confirm(cx)).or_else(|| self.talk_notice(at, cx));
        let item = self.item_dock(flows, at, cx).filter(|_| notice.is_none());
        let asks = match item.is_some() {
            true => None,
            false => self.ask_dock(asks, notice.is_some(), at, cx),
        };
        let docked = [self.working_line(at, cx), notice, item, asks];
        let chat = (self.overview.manager.chat.as_ref())
            .map(|(chat, _)| gpui::AnyView::from(chat.clone()).cached(whole()));
        column.child(div().flex_1().min_h_0().children(chat)).child(
            self.middle(
                (docked.into_iter().flatten())
                    .chain([self.compose_box(cx)])
                    .collect(),
            )
            .pb(px(BOTTOM)),
        )
    }
    /// As wide as the conversation, with the same edges.
    fn middle(&self, parts: Vec<gpui::Div>) -> gpui::Div {
        div()
            .flex_shrink_0()
            .px(px(SIDE))
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(chat::WIDTH))
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(BETWEEN))
                    .children(parts),
            )
    }

    /// What it is at, and for how long, while a turn runs.
    fn working_line(&self, at: u64, cx: &Context<Self>) -> Option<gpui::Div> {
        let line = |words: String, clock: Option<String>| {
            div()
                .debug_selector(|| "manager-working".into())
                .pl(px(T::S20 + T::S2))
                .pb(px(T::S6))
                .flex()
                .items_center()
                .gap(px(T::S12))
                .text_size(px(T::CARD_TITLE))
                .text_color(T::color(T::secondary()))
                .child(self.stand_glyph(Stand::Moving, true, cx))
                .child(div().min_w_0().truncate().child(words))
                .children(clock.map(|c| {
                    div()
                        .flex_shrink_0()
                        .font_features(T::tabular())
                        .text_color(T::color(T::muted()))
                        .child(c)
                }))
        };
        if self.overview.manager.talk.starting.is_some() {
            return Some(line(t!("正在开始…").into(), None));
        }
        let Manager::Up {
            session: Some(s), ..
        } = self.workspace.manager()
        else {
            return None;
        };
        let status = status_of(&self.workspace, s);
        if !status.moving() {
            return None;
        }
        let words = fibo_core::status::doing_line(&self.workspace, s, status, at)
            // Its own hands: which `fibo` command it is at tells the user nothing.
            .filter(|doing| !doing.contains("fibo "))
            .unwrap_or_else(|| status.label().to_owned());
        let clock = fibo_core::status::running_since(&self.workspace, s, at).map(|since| {
            self.tick_turn(cx);
            crate::workbench::layout::turn_clock(at.saturating_sub(since))
        });
        Some(line(words, clock))
    }

    fn talk_old_host(&self) -> gpui::Div {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(px(SIDE))
            .text_size(px(T::S14))
            .text_color(T::color(T::secondary()))
            .child(t!(
                "后台还是旧版，还没有总管。点标题行的「后台有更新」更新后再来。"
            ))
    }
    /// The first time: what it is for, and who answers.
    fn talk_intro(&self, cx: &Context<Self>) -> gpui::Div {
        let now = self.answering_agent();
        let choices = self.talk_choices(now);
        let none = choices.iter().all(|a| self.agent_missing(*a));
        let picks = choices.into_iter().map(|agent| {
            let place = format!("manager-pick-{}", self.host.agent_executable(agent));
            pill(place, String::new())
                .aria_label(self.host.agent_name(agent))
                .px(px(T::S14))
                .gap(px(T::S8))
                .when(agent == now && !none, |d| d.bg(soft()))
                .child(self.agent_icon(agent))
                .child(self.host.agent_name(agent))
                .on_click(cx.listener(move |this, _, _, cx| this.pick_agent(agent, cx)))
        });
        div()
            .debug_selector(|| "manager-first".into())
            .pb(px(T::S16))
            .flex()
            .flex_col()
            .gap(px(T::S12))
            .child(
                div()
                    .text_size(px(FIRST_TITLE))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(T::color(T::primary()))
                    .child(t!("有活就说，它去派人做")),
            )
            .child(
                div()
                    .text_size(px(chat::TEXT))
                    .line_height(gpui::relative(1.6))
                    .text_color(T::color(T::secondary()))
                    .child(match none {
                        true => t!("这台电脑上还没有能用的 CLI。装好一个，再点它："),
                        false => t!(
                            "它会拆成几步、开会话去做、盯着做完，要你拿主意的才来问。先挑一个来答，以后随时能换。"
                        ),
                    }),
            )
            .child(
                div()
                    .ml(px(-T::S14))
                    .flex()
                    .flex_wrap()
                    .gap(px(T::S4))
                    .children(picks),
            )
    }

    /// 新对话, or another Agent, before it takes the place of the conversation there is.
    fn talk_confirm(&self, cx: &Context<Self>) -> Option<gpui::Div> {
        let again = self.overview.manager.talk.again.clone()?;
        let manager = self.workspace.manager();
        match manager {
            Manager::Up { terminal, .. } if terminal.id == again.terminal => {}
            _ => return None,
        }
        let name = self.host.agent_name(again.agent);
        let words = match manager.idle(&self.workspace) {
            true => t!("现在的对话到这里为止，往上翻还看得到；派出去的活和进度都还在。"),
            false => t!("它正在做事，这会打断它。派出去的活和进度都还在。"),
        };
        Some(
            self.told(t!("用 {name} 开始新对话？", name), words.into())
                .debug_selector(|| "manager-confirm".into())
                .child(
                    choices()
                        .child(
                            strong("manager-again-yes", t!("开始")).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let terminal = again.terminal.clone();
                                    this.start_manager(Some(again.agent), Some(terminal), cx)
                                },
                            )),
                        )
                        .child(
                            pill("manager-again-no", t!("算了").into())
                                .text_color(T::color(T::secondary()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.overview.manager.talk.again = None;
                                    cx.notify();
                                })),
                        ),
                ),
        )
    }
    fn talk_notice(&self, at: u64, cx: &Context<Self>) -> Option<gpui::Div> {
        let talk = &self.overview.manager.talk;
        // What it waits for comes before why another could not take its place.
        let waits = self.manager_status().is_some_and(Status::blocked);
        if let Some(note) = talk.note.clone().filter(|_| !waits) {
            return Some(
                self.told(t!("没能开始").into(), note)
                    .child(
                        choices().child(strong("manager-retry", t!("再试一次")).on_click(
                            cx.listener(|this, _, _, cx| {
                                let talk = &mut this.overview.manager.talk;
                                talk.note = None;
                                let (agent, place) = (talk.tried.take())
                                    .unwrap_or_else(|| (this.picked_agent(), None));
                                this.start_manager(agent, place, cx);
                            }),
                        )),
                    ),
            );
        }
        if talk.starting.is_some() {
            return None;
        }
        let name = self.host.agent_name(self.answering_agent());
        match self.workspace.manager() {
            Manager::Never if !self.linked_manager() => None,
            _ if self.linked_offline() => Some(self.told(
                t!("连不上值守的那台电脑").into(),
                t!("值守总管暂时离线，恢复连接后可继续原对话。").into(),
            )),
            Manager::Never => None,
            Manager::Down {
                lost, exit, last, ..
            } => Some(self.talk_down(name, lost, exit, last.is_some(), cx)),
            Manager::Up { session, .. } => {
                let status = self.manager_status()?;
                if let Some(s) = session
                    && status == Status::Error
                {
                    return Some(self.talk_stopped(name, s, at, cx));
                }
                if !status.blocked() {
                    return None;
                }
                let approval = session.and_then(|s| self.approval_of(s));
                Some(self.talk_waits(name, approval, cx))
            }
        }
    }
    fn talk_down(
        &self,
        name: String,
        lost: bool,
        exit: Option<i32>,
        goes_on: bool,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let (head, why) = match exit {
            _ if lost => (
                t!("{name} 停了", name),
                t!("后台重启过，它跟着停了。聊过的和派出去的活都在。").to_owned(),
            ),
            Some(127) => (
                t!("没找到 {name} 的命令", name),
                t!("装好后再开始，或者换一个来答。").to_owned(),
            ),
            Some(code) if code != 0 => (
                t!("{name} 退出了", name),
                t!("退出码 {code}。聊过的和派出去的活都在。", code),
            ),
            _ => (
                t!("{name} 退出了", name),
                t!("聊过的和派出去的活都在，再说一句就接着聊。").to_owned(),
            ),
        };
        let words = match goes_on {
            true => t!("接着聊"),
            false => t!("重新开始"),
        };
        self.told(head, why)
            .debug_selector(|| "manager-down".into())
            .child(
                choices().child(strong("manager-resume", words).on_click(cx.listener(
                    move |this, _, _, cx| this.start_manager(this.picked_agent(), None, cx),
                ))),
            )
    }
    /// Its turn ended on an error: what the limit's line says, and going on once it renews.
    fn talk_stopped(
        &self,
        name: String,
        session: &AgentSession,
        at: u64,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let content = self.workspace.content.get(&session.id);
        let renews = content.and_then(|c| fibo_core::quota_limit::renews_at(c));
        // Another one can take its place at once: what was handed out is not in its memory.
        let other = (self.talk_choices(session.runtime).into_iter())
            .find(|a| *a != session.runtime && !self.agent_missing(*a))
            .filter(|_| !self.linked_manager());
        let (head, why) = match renews {
            Some(when) if when > at => (
                t!("{name} 的额度用完了", name),
                t!(
                    "{when} 恢复。派出去的活和进度都还在，换谁来答都看得到。",
                    when = fibo_core::time::upcoming(when, at)
                ),
            ),
            Some(_) => (
                t!("{name} 的额度用完了", name),
                t!("已经到了恢复的时间。").to_owned(),
            ),
            None => (
                t!("{name} 没做完就停了", name),
                (content.and_then(|c| fibo_core::quota_limit::stopped_on(c, at)))
                    .or_else(|| content.map(|c| fibo_core::content::short(&c.error, 200)))
                    .unwrap_or_default(),
            ),
        };
        let spent = renews.is_some_and(|when| when > at);
        let on = strong("manager-go-on", t!("接着做"))
            .on_click(cx.listener(|this, _, _, cx| this.say(t!("接着做").into(), cx)));
        let swap = other.filter(|_| spent).map(|agent| {
            let words = t!("让 {name} 答", name = self.host.agent_name(agent));
            strong("manager-swap", &words)
                .on_click(cx.listener(move |this, _, _, cx| this.swap_manager(agent, cx)))
        });
        self.told(head, why)
            .debug_selector(|| "manager-stopped".into())
            .children(
                self.continue_row(&session.id, true, None, cx)
                    .map(|row| div().pt(px(T::S4)).child(row)),
            )
            .child(
                choices()
                    .children(swap)
                    .when(!spent, |d| d.child(on))
                    .child(self.look_button(cx)),
            )
    }
    /// The one that stopped is asked nothing: there is nothing running to cut off.
    fn swap_manager(&mut self, agent: Agent, cx: &mut Context<Self>) {
        if let Manager::Up { terminal, .. } = self.workspace.manager() {
            let terminal = terminal.id.clone();
            self.start_manager(Some(agent), Some(terminal), cx);
        }
    }
    fn look_button(&self, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        pill("manager-look", t!("看终端").into())
            .text_color(T::color(T::secondary()))
            .on_click(cx.listener(|this, _, _, cx| this.show_talk_terminal(true, cx)))
    }

    /// It stands at a prompt: an approval is answered here, anything else in its terminal.
    fn talk_waits(
        &self,
        name: String,
        approval: Option<approve::Approval>,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let Some(approval) = approval else {
            return self
                .told(
                    t!("{name} 在终端里等你", name),
                    t!("它停在一个要你选的地方，要在终端里答。").into(),
                )
                .debug_selector(|| "manager-waits".into())
                .child(
                    choices().child(
                        strong("manager-look", t!("看终端")).on_click(
                            cx.listener(|this, _, _, cx| this.show_talk_terminal(true, cx)),
                        ),
                    ),
                );
        };
        let asked = self.approving(&approval);
        let seen = asked.is_some_and(approve::Approving::seen);
        let note = asked.map(approve::Approving::note).unwrap_or_default();
        let about = match asked {
            Some(a) if a.read() && !seen => {
                t!("这里显示不全它要做什么，到终端里看了再定。").to_owned()
            }
            _ if !note.is_empty() => note,
            _ => t!("{name} 遇到要你点头的，会先停下来问。", name),
        };
        self.told(t!("它要做一件事，准吗？").into(), about)
            .debug_selector(|| "manager-approval".into())
            .child(
                div()
                    .id("manager-command")
                    .mt(px(T::S4))
                    .max_h(px(COMMAND_MOST))
                    .overflow_y_scroll()
                    .px(px(T::S12))
                    .py(px(T::S8))
                    .rounded(px(T::S10))
                    .bg(T::color(T::button_hover()))
                    .font_family("Menlo")
                    .text_size(px(T::MONO_SIZE))
                    .text_color(T::color(T::primary()))
                    .child(approve::subject(asked, &approval)),
            )
            .children(
                asked
                    .and_then(approve::Approving::refused)
                    .map(|why| label(why).text_color(Tone::Danger.ink())),
            )
            .child(
                choices()
                    .when(seen, |d| {
                        let yes = strong("manager-allow", t!("准"));
                        d.child(self.answers(yes, asked, true, cx))
                    })
                    .child(self.answers(pill("manager-deny", t!("不准").into()), asked, false, cx))
                    .child(self.look_button(cx)),
            )
    }
    fn told(&self, head: String, why: String) -> gpui::Div {
        plate()
            .pt(px(T::S16))
            .pr(px(T::S20))
            .pb(px(T::S14))
            .pl(px(T::S20 + T::S2))
            .gap(px(T::S4))
            .child(
                div()
                    .text_size(px(T::S16 + T::S2))
                    .line_height(gpui::relative(1.4))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(T::color(T::primary()))
                    .child(head),
            )
            .when(!why.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(T::S14))
                        .line_height(gpui::relative(1.6))
                        .text_color(T::color(T::secondary()))
                        .child(why),
                )
            })
    }
}
fn choices() -> gpui::Div {
    div()
        .pt(px(T::S8))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(T::S4))
}
fn whole() -> gpui::StyleRefinement {
    let mut style = gpui::StyleRefinement::default();
    style.size.width = Some(gpui::relative(1.).into());
    style.size.height = Some(gpui::relative(1.).into());
    style
}
