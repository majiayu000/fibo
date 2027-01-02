//! The box at the bottom: what the user writes to 总管, who answers it, and the round button
//! that sends, or stops it while it works and nothing is written.
use super::*;

const PAD_LEFT: f32 = 22.;
const TEXT_LINE: f32 = 26.;
/// What is written gets this tall, then scrolls.
const MOST: f32 = TEXT_LINE * 8.;
const SEND: f32 = 34.;
const MENU_W: f32 = 236.;
const MENU_RADIUS: f32 = 16.;
const ICON: f32 = 16.;

#[derive(Default)]
pub(super) struct Compose {
    pub(super) field: Option<(Entity<Field>, gpui::Subscription)>,
    pub(super) menu: Option<Menu>,
    /// Who is to answer, picked before there is a conversation.
    pub(super) pick: Option<Agent>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Menu {
    Who,
    More,
}
impl Compose {
    pub(super) fn toggle(&mut self, menu: Menu) {
        self.menu = (self.menu != Some(menu)).then_some(menu);
    }
}

impl Workbench {
    /// Its fields are there before the page is drawn.
    pub(super) fn ready_to_write(&mut self, cx: &mut Context<Self>) {
        if self.overview.manager.compose.field.is_some() {
            return;
        }
        let field = cx.new(|cx| {
            Field::new(t!("跟总管说"), "", cx)
                .composer(MOST)
                .placeholder(t!("派活，或者问进度"))
        });
        let events = cx.subscribe(&field, |this, _, event, cx| match event {
            FieldEvent::Submit => this.say_written(cx),
            FieldEvent::Cancel => this.step_back(cx),
            FieldEvent::ClickOut => {}
        });
        self.overview.manager.compose.field = Some((field, events));
    }
    fn written(&self, cx: &gpui::App) -> bool {
        (self.overview.manager.compose.field.as_ref())
            .is_some_and(|(field, _)| !field.read(cx).text.trim().is_empty())
    }
    fn say_written(&mut self, cx: &mut Context<Self>) {
        let Some(field) = (self.overview.manager.compose.field.as_ref()).map(|(f, _)| f.clone())
        else {
            return;
        };
        // Enter in the middle of a composition is the input method's and never comes here;
        // the button sends what the box shows.
        if !self.written(cx) || self.linked_offline() {
            return;
        }
        let text = field.update(cx, |f, cx| f.take(cx));
        self.say(text, cx);
        // The button took the keyboard; the next words go where these did.
        self.nav.pending_focus = true;
    }
    /// Puts words in the box, after what is there, with the keyboard in it.
    pub(super) fn write_to_manager(&mut self, text: &str, cx: &mut Context<Self>) {
        self.ready_to_write(cx);
        if let Some((field, _)) = &self.overview.manager.compose.field {
            field.update(cx, |f, cx| {
                let before = f.text.trim_end().to_owned();
                f.set_text(&match before.is_empty() {
                    true => text.to_owned(),
                    false => format!("{before}\n{text}"),
                });
                cx.notify();
            });
        }
        self.nav.pending_focus = true;
        cx.notify();
    }

    /// Who answers now, or will once something is said.
    pub(super) fn answering_agent(&self) -> Agent {
        let compose = &self.overview.manager.compose;
        match self.workspace.manager() {
            up @ Manager::Up { .. } => up.agent(),
            other => compose.pick.or(other.agent()),
        }
        .unwrap_or_else(|| {
            let first = self.workspace.settings.default_agent;
            (self.talk_choices(first).first().copied()).unwrap_or(first)
        })
    }
    /// For starting it: None goes on with its last conversation.
    pub(super) fn picked_agent(&self) -> Option<Agent> {
        match self.workspace.manager() {
            Manager::Down { last: Some(_), .. } => self.overview.manager.compose.pick,
            _ => Some(self.answering_agent()),
        }
    }

    pub(super) fn compose_box(&self, cx: &Context<Self>) -> gpui::Div {
        let agent = self.answering_agent();
        let name = self.host.agent_name(agent);
        let working = !self.workspace.manager().idle(&self.workspace);
        let written = self.written(cx);
        let stops = working && !written;
        let send = div()
            .id("manager-send")
            .debug_selector(|| "manager-send".into())
            .role(gpui::accesskit::Role::Button)
            .aria_label(if stops { t!("停下") } else { t!("发送") })
            .size(px(SEND))
            .flex_shrink_0()
            .rounded(px(SEND / 2.))
            .flex()
            .items_center()
            .justify_center()
            .map(|d| match stops || written {
                true => d
                    .bg(T::color(T::accent()))
                    .cursor_pointer()
                    .hover(|s| s.bg(T::color(T::accent()).opacity(0.86))),
                false => d.bg(T::color(T::control())),
            })
            .child(
                gpui::svg()
                    .path(if stops {
                        "icons/stop.svg"
                    } else {
                        "icons/arrow-up.svg"
                    })
                    .size(px(ICON))
                    .text_color(T::color(T::on_accent())),
            )
            .when(stops || written, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| match stops {
                    true => this.stop_manager(cx),
                    false => this.say_written(cx),
                }))
            })
            .when(stops, |d| {
                d.tooltip(diagnostics::tip(vec![t!("让它停下这一轮").into()]))
            });
        plate()
            .debug_selector(|| "manager-box".into())
            .relative()
            .pt(px(T::S14))
            .pr(px(T::S10))
            .pb(px(T::S10))
            .pl(px(PAD_LEFT))
            .gap(px(T::S6))
            .child(
                div()
                    .pr(px(T::S10))
                    .text_size(px(chat::TEXT))
                    .line_height(px(TEXT_LINE))
                    .children(
                        self.overview
                            .manager
                            .compose
                            .field
                            .iter()
                            .map(|(f, _)| f.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        pill("manager-who", String::new())
                            .aria_label(t!("谁来答：{name}", name))
                            .ml(px(-T::S10))
                            .gap(px(T::S8))
                            .text_color(T::color(T::secondary()))
                            .child(self.agent_icon(agent))
                            .child(name)
                            .when(!self.linked_manager(), |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    this.overview.manager.compose.toggle(Menu::Who);
                                    cx.notify();
                                }))
                            }),
                    )
                    .child(send),
            )
            .children(self.who_menu(cx))
    }
    pub(super) fn agent_icon(&self, agent: Agent) -> gpui::AnyElement {
        let hue = agent.brand_color().map(T::color);
        crate::workbench::board::agent_mark_in(
            agent,
            &self.host.agent_name(agent),
            hue.unwrap_or(T::color(T::secondary())),
            ICON,
        )
    }

    /// Every Agent this computer has. Picking another one ends this conversation: it says so.
    fn who_menu(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        if self.overview.manager.compose.menu != Some(Menu::Who) {
            return None;
        }
        let now = self.answering_agent();
        let up = matches!(self.workspace.manager(), Manager::Up { .. });
        let rows = (self.talk_choices(now).into_iter()).map(|agent| {
            let place = format!("manager-with-{}", self.host.agent_executable(agent));
            let missing = self.agent_missing(agent);
            let name = self.host.agent_name(agent);
            menu_row(place)
                .aria_label(name.clone())
                .child(self.agent_icon(agent))
                .child(div().flex_1().min_w_0().truncate().child(match missing {
                    true => t!("{name}（没装）", name),
                    false => name,
                }))
                .when(agent == now, |d| {
                    d.child(
                        gpui::svg()
                            .path("icons/check.svg")
                            .size(px(ICON))
                            .text_color(T::color(T::secondary())),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| this.pick_agent(agent, cx)))
        });
        let rows: Vec<_> = rows.collect();
        let note = match up {
            true => t!("换一个会开始新的对话，派出去的活和进度都还在"),
            false => t!("派出去的活和进度，谁来答都看得到"),
        };
        Some(
            menu(cx)
                .left(px(T::S12))
                .bottom(px(SEND + T::S10 * 2.))
                .children(rows)
                .child(
                    div()
                        .px(px(T::S12))
                        .pt(px(T::S6))
                        .pb(px(T::S8))
                        .text_size(px(T::SMALL))
                        .line_height(gpui::relative(1.5))
                        .text_color(T::color(T::muted()))
                        .child(note),
                )
                .into_deferred(),
        )
    }
    /// From now on, `agent` answers.
    pub(super) fn pick_agent(&mut self, agent: Agent, cx: &mut Context<Self>) {
        self.overview.manager.compose.menu = None;
        cx.notify();
        if self.agent_missing(agent) {
            return self.say_not_installed(agent, cx);
        }
        let current = self.answering_agent();
        match self.workspace.manager() {
            Manager::Up { terminal, .. } if agent != current => {
                let terminal = terminal.id.clone();
                self.overview.manager.talk.again = Some(talk::Again { terminal, agent });
            }
            Manager::Up { .. } => {}
            // Its last conversation is this Agent's: it goes on with that one.
            other if other.agent() == Some(agent) => self.overview.manager.compose.pick = None,
            _ => self.overview.manager.compose.pick = Some(agent),
        }
        self.nav.pending_focus = true;
    }

    /// Under the title's 「···」.
    pub(super) fn more_menu(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        if self.overview.manager.compose.menu != Some(Menu::More) {
            return None;
        }
        let up = match self.workspace.manager() {
            Manager::Up { terminal, .. } => Some(terminal.id.clone()),
            _ => None,
        };
        let terminal = self.overview.manager.talk.terminal;
        let close = |this: &mut Self| this.overview.manager.compose.menu = None;
        let agent = self.answering_agent();
        Some(
            menu(cx)
                .top(px(BAR - T::S4))
                .left(px(SIDE))
                .when(up.is_some(), |d| {
                    d.child(
                        menu_row("manager-terminal".into())
                            .child(if terminal {
                                t!("看对话")
                            } else {
                                t!("看终端")
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                close(this);
                                this.show_talk_terminal(!terminal, cx);
                            })),
                    )
                })
                .when_some(up.filter(|_| !self.linked_manager()), |d, terminal| {
                    d.child(
                        menu_row("manager-again".into())
                            .child(t!("新对话"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                close(this);
                                let terminal = terminal.clone();
                                this.overview.manager.talk.again =
                                    Some(talk::Again { terminal, agent });
                                cx.notify();
                            })),
                    )
                })
                .children(self.manager_rules().map(|path| {
                    menu_row("manager-rules".into())
                        .child(t!("我的规则"))
                        .tooltip(diagnostics::tip(vec![
                            t!("写给总管的规矩，它每次开始都会读；改完开个新对话就生效").into(),
                        ]))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            close(this);
                            cx.open_with_system(&path);
                            cx.notify();
                        }))
                }))
                .into_deferred(),
        )
    }
    /// The user's own rules, once the folder is there; None in a window on another computer,
    /// which has the file.
    fn manager_rules(&self) -> Option<std::path::PathBuf> {
        if self.host.attached() || self.linked_manager() {
            return None;
        }
        let folder = self.workspace.manager_folder()?;
        Some(std::path::Path::new(folder).join(fibo_core::model::MANAGER_RULES))
    }
    /// Under an open menu and over everything else: a press there only closes the menu.
    pub(super) fn menu_backdrop(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        self.overview.manager.compose.menu?;
        Some(
            gpui::deferred(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .occlude()
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.overview.manager.compose.menu = None;
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

fn menu(cx: &Context<Workbench>) -> gpui::Div {
    div()
        .absolute()
        .w(px(MENU_W))
        .p(px(T::S6))
        .flex()
        .flex_col()
        .rounded(px(MENU_RADIUS))
        .bg(T::color(T::popover()))
        .border(px(T::BORDER_WIDTH))
        .border_color(T::color(T::card_border()))
        .shadow_lg()
        .occlude()
        // A press on the menu is not one on what is under it.
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
}
trait Above {
    fn into_deferred(self) -> gpui::AnyElement;
}
impl Above for gpui::Div {
    fn into_deferred(self) -> gpui::AnyElement {
        gpui::deferred(self).with_priority(2).into_any_element()
    }
}
fn menu_row(id: String) -> gpui::Stateful<gpui::Div> {
    let place = id.clone();
    div()
        .id(gpui::SharedString::from(id))
        .debug_selector(move || place)
        .role(gpui::accesskit::Role::Button)
        .h(px(T::ROW + T::S6))
        .px(px(T::S12))
        .rounded(px(T::S10))
        .flex()
        .items_center()
        .gap(px(T::S10))
        .text_size(px(T::CARD_TITLE))
        .text_color(T::color(T::primary()))
        .cursor_pointer()
        .hover(|s| s.bg(T::color(T::button_hover())))
}
