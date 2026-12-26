//! The top bar's status counts and title controls, the connection notice and the
//! empty tab.
use super::*;

impl Workbench {
    /// The top bar's count per status across every open session, grouped and hidden as
    /// the overview does; one opens the overview with that group shown.
    /// The terminal style's right end of the status line: `✕ 2  ◐ 1  ✓ 3`, each a way
    /// into 鸟瞰. Zero counts are left out.
    pub(super) fn status_glyphs(&self, cx: &Context<Self>) -> gpui::Div {
        // This machine's sessions in Fibo's terminals, of those the top bar's 需要你 counts.
        let facts = self.facts();
        let counts = [self.needs_you().len(), facts.working, facts.review];
        const SHOWN: [Status; 3] = [Status::Error, Status::Running, Status::Review];
        let mut row = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(T::S10))
            .font_features(T::tabular());
        for (group, count) in SHOWN.into_iter().zip(counts).filter(|(_, n)| *n > 0) {
            row = row.child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "status-{}",
                        group.label()
                    )))
                    .flex()
                    .gap(px(T::S4))
                    .cursor_pointer()
                    .child(glyph(group))
                    .child(count.to_string())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if group == Status::Running {
                            this.overview.show_running = true;
                        }
                        this.show_overview(cx);
                    })),
            );
        }
        row
    }
    /// The sidebar button beside the traffic lights: on the sidebar's top row while it is
    /// open, on the main title row once it is folded away, so it never moves.
    pub(in crate::workbench) fn sidebar_toggle(
        &self,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        // T3 Code's mark: the panel with a chevron saying which way a click moves it.
        icon_button(
            "sidebar-toggle",
            if self.sidebar_folded() {
                "icons/sidebar-open.svg"
            } else {
                "icons/sidebar.svg"
            },
            if self.sidebar_folded() {
                t!("展开左栏")
            } else {
                t!("收起左栏")
            },
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)))
        .tooltip(keyed_tip(
            if self.sidebar_folded() {
                t!("展开左栏")
            } else {
                t!("收起左栏")
            },
            crate::keymap::Action::ToggleSidebar,
            cx,
        ))
    }
    /// Empty title-bar space moves the window and zooms it on a double press, as the
    /// system title bar did before the top bar replaced it.
    pub(in crate::workbench) fn title_drag_area(
        &self,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id("title-drag")
            .flex_1()
            .h_full()
            // Where the system moves the window itself; macOS goes by the handlers below.
            .window_control_area(gpui::WindowControlArea::Drag)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, _| this.title_drag = true),
            )
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, _| this.title_drag = false),
            )
            .on_mouse_move(cx.listener(|this, _, window, _| {
                if std::mem::take(&mut this.title_drag) {
                    window.start_window_move();
                }
            }))
            .on_click(|event, window, _| {
                if event.click_count() == 2 {
                    window.titlebar_double_click();
                }
            })
    }
}

/// Minimize, maximize and close, where the system leaves them to the app. Marked as window
/// controls, not given handlers: the system then treats them as its own, so hovering maximize
/// offers its layouts and a click behaves as anywhere else.
pub(super) fn window_buttons(window: &Window) -> gpui::Div {
    use gpui::WindowControlArea as Area;
    // Glyphs of the system's icon font, as its own title bars draw them.
    let maximize = if window.is_maximized() {
        "\u{e923}"
    } else {
        "\u{e922}"
    };
    let button = |id: &'static str, glyph: &'static str, area: Area| {
        div()
            .id(id)
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .w(px(T::WINDOW_BUTTON_WIDTH))
            .h_full()
            .font_family("Segoe MDL2 Assets")
            .text_size(px(T::WINDOW_BUTTON_GLYPH))
            .text_color(T::color(T::secondary()))
            .window_control_area(area)
            .child(glyph)
    };
    div()
        .flex()
        .flex_shrink_0()
        .h_full()
        .child(
            button("window-minimize", "\u{e921}", Area::Min)
                .hover(|d| d.bg(T::color(T::selection()))),
        )
        .child(
            button("window-maximize", maximize, Area::Max)
                .hover(|d| d.bg(T::color(T::selection()))),
        )
        .child(button("window-close", "\u{e8bb}", Area::Close).hover(|d| {
            d.bg(gpui::rgb(T::WINDOW_CLOSE_HOVER))
                .text_color(gpui::white())
        }))
}

impl Workbench {
    /// One line under the tabs for a connection problem: a sentence the user can act on,
    /// the raw errors on hover, and 「重新连接」 when the host itself is unreachable.
    pub(super) fn notice_strip(
        &self,
        id: &'static str,
        text: &str,
        details: Vec<String>,
        reconnect: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (_, ink, bg) = Tone::Warn.colors();
        let details: Vec<String> = details.into_iter().filter(|d| !d.is_empty()).collect();
        let message = div()
            .id(id)
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(T::S8))
            .child(
                div()
                    .size(px(T::DOT))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(Tone::Warn.dot()),
            )
            .child(div().truncate().child(text.to_string()))
            .when(!details.is_empty(), |d| {
                d.tooltip(diagnostics::tip(details))
            });
        div()
            .flex()
            .items_center()
            .gap(px(T::S8))
            .px(px(T::S14))
            .py(px(T::S2))
            .bg(bg)
            .text_size(px(T::META))
            .text_color(ink)
            .child(message)
            .child(div().flex_1())
            .when(reconnect, |d| {
                let text = if self.reconnecting {
                    t!("连接中…")
                } else {
                    t!("重新连接")
                };
                d.child(
                    button("reconnect-host", text)
                        .flex_shrink_0()
                        .text_color(ink)
                        .on_click(cx.listener(|this, _, _, cx| this.reconnect(cx))),
                )
            })
    }
    /// A cut-off link in words, as (the strip, the status bar). Once the outage's one host
    /// start failed and nothing is trying, neither promises a reconnect: only 「重新连接」
    /// moves it from there.
    pub(in crate::workbench) fn cut_off_words(gave_up: bool) -> (&'static str, &'static str) {
        match gave_up {
            true => (t!("后台连接断开，没能重新连上"), t!("后台断开，没能重连")),
            false => (t!("后台连接断开，正在重新连接…"), t!("后台断开，正在重连")),
        }
    }
    pub(in crate::workbench) fn gave_up_reconnecting(&self) -> bool {
        self.store.start_failed() && !self.reconnecting
    }
    /// The link has been cut off long enough for its strip: this machine's window starts its
    /// host once per outage, the way 「重新连接」 does (`reconnect` leaves a host that still
    /// answers alone; a takeover never refuses the socket). Another machine's forward
    /// reconnects by itself, and a restart under way starts its own host.
    pub(in crate::workbench) fn start_lost_host(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.restarting || crate::attach::Host::of(self.store.socket()).attached() {
            return;
        }
        if self.store.start_host_once() {
            self.reconnect(cx);
        }
    }
    /// Starts a host when none answers; the status link then resubscribes on its own.
    pub(in crate::workbench) fn reconnect(&mut self, cx: &mut Context<Self>) {
        if self.reconnecting {
            return;
        }
        self.reconnecting = true;
        cx.notify();
        let socket = self.store.socket().to_owned();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    if crate::lifecycle::connected_host(&socket)? {
                        return Ok(());
                    }
                    let root = socket
                        .parent()
                        .ok_or_else(|| std::io::Error::other(t!("找不到运行目录")))?;
                    crate::lifecycle::spawn_host(root, None)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.reconnecting = false;
                if let Err(e) = result {
                    this.store.note_start_failed();
                    this.error = Some(t!("没能启动后台：{e}", e));
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Workbench {
    /// A new terminal in the shown space with `agent` started in it.
    pub(in crate::workbench) fn run_agent_here(&mut self, agent: Agent, cx: &mut Context<Self>) {
        self.tasks.last_agent = Some(agent);
        self.tasks.chosen_agent = Some(agent);
        self.launch(false, None, cx);
        // Its hook may have been installed or removed from a terminal since the last read.
        self.read_hooks(cx);
    }
    /// The Agent an empty tab offers first: the last one picked, else the default.
    /// A tab with no terminal yet, a new space's first view: where work starts, one solid
    /// button for the Agent used last, the other Agents and a bare shell as quiet links.
    pub(super) fn empty_tab(&self, cx: &Context<Self>) -> gpui::Div {
        let space = self
            .workspace
            .spaces
            .iter()
            .find(|s| s.id == self.nav.space);
        let first = self.first_agent();
        // Each link is its mark and its name in one piece, so a wrapped row never starts
        // or ends on a separator as the old `·` between names did.
        let link = |id: String, text: String, mark: Option<gpui::AnyElement>| {
            marked_button(id, text, mark)
                .px(px(T::S4))
                .text_color(T::color(T::link()))
        };
        let mark = |agent: Agent, ink| {
            super::super::board::agent_mark_in(agent, &self.host.agent_name(agent), ink, T::SMALL)
        };
        let mut others = vec![];
        let (found, missing): (Vec<Agent>, Vec<Agent>) = self
            .host
            .agents()
            .into_iter()
            .filter(|a| *a != first)
            .partition(|a| !self.agent_missing(*a));
        for agent in found {
            others.push(
                link(
                    format!("empty-tab-{}", self.host.agent_executable(agent)),
                    self.host.agent_name(agent),
                    Some(mark(agent, T::color(T::link()))),
                )
                .on_click(
                    cx.listener(move |this, _, _, cx| this.start_from_empty_tab(Some(agent), cx)),
                )
                .into_any_element(),
            );
        }
        // Not on the login shell's PATH: still listed, after the others and greyed, so a
        // click says what is missing instead of a shell's 「command not found」.
        for agent in missing {
            others.push(
                link(
                    format!("empty-tab-{}", self.host.agent_executable(agent)),
                    t!("{name}（没装）", name = self.host.agent_name(agent)),
                    Some(mark(agent, T::color(T::muted()))),
                )
                .text_color(T::color(T::muted()))
                .on_click(cx.listener(move |this, _, _, cx| this.say_not_installed(agent, cx)))
                .into_any_element(),
            );
        }
        others.push(
            link("empty-tab-new".into(), t!("空终端").into(), None)
                .on_click(cx.listener(|this, _, _, cx| this.start_from_empty_tab(None, cx)))
                .into_any_element(),
        );
        let split = crate::keymap::current(cx)
            .chords(crate::keymap::Action::SplitRight)
            .first()
            .map(|c| c.display());
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(T::S12))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(T::S4))
                    .child(
                        div()
                            .text_size(px(T::CARD_TITLE))
                            .text_color(T::color(T::primary()))
                            .child(match space {
                                Some(s) => t!("在 {name} 里开始", name = s.name),
                                None => t!("在这里开始").to_owned(),
                            }),
                    )
                    .when_some(space, |d, s| d.child(self.space_dir_line(s, cx))),
            )
            .children(space.and_then(|s| self.dir_picker(s, cx)))
            .children(space.and_then(|s| self.worktree_switch(&s.id, cx)))
            .child(if self.host.has_agent(first) {
                super::super::overview::solid(marked_button(
                    format!("empty-tab-{}", self.host.agent_executable(first)),
                    t!("运行 {name}", name = self.host.agent_name(first)),
                    Some(mark(first, T::color(T::on_accent()))),
                ))
                .px(px(T::S16))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.agent_missing(first) {
                        this.say_not_installed(first, cx);
                    } else {
                        this.start_from_empty_tab(Some(first), cx);
                    }
                }))
                .into_any_element()
            } else if self.tasks.probing {
                label(t!("正在查找…")).into_any_element()
            } else {
                button("retry-agents", t!("没能读取 Agent 列表，点击重试"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.error = None;
                        this.probe_agents(cx);
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .child(
                div()
                    .max_w(px(T::HERE_WIDTH * 1.5))
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .items_center()
                    .gap_x(px(T::S12))
                    .gap_y(px(T::S4))
                    .text_size(px(T::SMALL))
                    .children(others),
            )
            .when_some(split, |d, keys| {
                d.child(label(t!("打开后可以右键分屏，或按 {keys} 向右分屏", keys)))
            })
    }
}

/// A hover tip naming what a button does and the keys that do the same, as the user has
/// bound them now, so a mouse user learns the shortcut from the button.
pub(in crate::workbench) fn keyed_tip(
    text: &str,
    action: crate::keymap::Action,
    cx: &gpui::App,
) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
    let keys = crate::keymap::current(cx)
        .chords(action)
        .first()
        .map(|c| c.display());
    let tip: gpui::SharedString = match keys {
        Some(keys) => format!("{text}  {keys}").into(),
        None => text.to_owned().into(),
    };
    move |_, cx| cx.new(|_| TextTip(tip.clone())).into()
}

impl Workbench {
    /// The login shell was asked and has no such command; unknown counts as there.
    pub(in crate::workbench) fn agent_missing(&self, agent: Agent) -> bool {
        self.tasks
            .found
            .as_ref()
            .is_some_and(|found| !found.contains(&self.host.agent_executable(agent)))
    }
    pub(in crate::workbench) fn say_not_installed(&mut self, agent: Agent, cx: &mut Context<Self>) {
        self.error = Some(t!(
            "没在登录 shell 里找到 {executable}：先在终端里装好它，再点一次（装好后 Fibo 会重新查找）",
            executable = self.host.agent_executable(agent)
        ));
        // Ask again, so the next click finds what was installed meanwhile.
        self.tasks.found = None;
        self.probe_agents(cx);
        cx.notify();
    }
}

/// `widgets::button` with a CLI's mark before its words.
pub(in crate::workbench) fn marked_button(
    id: String,
    text: String,
    mark: Option<gpui::AnyElement>,
) -> gpui::Stateful<gpui::Div> {
    let text = gpui::SharedString::from(text);
    div()
        .id(gpui::SharedString::from(id))
        .role(gpui::accesskit::Role::Button)
        .aria_label(text.clone())
        .h(px(T::ROW))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(T::S6))
        .rounded(px(T::CONTROL_RADIUS))
        .text_size(px(T::SMALL))
        .cursor_pointer()
        .hover(|s| s.bg(T::color(T::button_hover())))
        .when_some(mark, |d, m| d.child(m))
        .child(text)
}

impl Workbench {
    /// The window's outermost box: its ground, text and font.
    pub(in crate::workbench) fn window_root(cx: &Context<Self>) -> gpui::Div {
        let terminal_style = crate::ui::style::current(cx) == crate::ui::style::Style::Terminal;
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(T::base())
            .text_color(T::color(T::primary()))
            .text_size(px(T::BODY_SIZE))
            .line_height(gpui::relative(T::LINE_HEIGHT))
            .font_family(T::UI_FONT)
            .when(terminal_style, |d| d.font(T::mono(cx)))
    }
    /// What lies over the window's content, the same whichever machine's main area is
    /// drawn: menus, the search, settings and diagnostics, and the window's own keys.
    pub(in crate::workbench) fn window_layers(
        &mut self,
        mut root: gpui::Div,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        // 标记完成 runs leave their panes for the sidebar: over everything but the menus.
        if let Some(overlay) = self.completing_overlay(window) {
            root = root.child(overlay);
        }
        if let Some(menu) = &self.layout.menu {
            root = root.child(self.menu_view(menu, cx));
        }
        if let Some(position) = self.sidebar.view_menu {
            root = root.child(self.view_menu_view(position, cx));
        }
        if self.phones.open {
            root = root.child(self.phones_panel(window, cx));
        }
        root = root.children(self.overlays(cx));
        if let Some(position) = self.layout.icon_menu {
            root = root.child(self.icon_menu_view(position, cx));
        }
        if let Some((id, position)) = &self.layout.tab_menu {
            root = root.child(self.tab_menu_view(id, *position, cx));
        }
        if let Some((host, id, position)) = &self.layout.session_menu {
            root = root.children(self.session_menu_view(host.as_deref(), id, *position, cx));
        }
        root = root.children(self.sidebar_menus(cx));
        if let Some(closing) = &self.layout.confirm_close {
            root = root.child(self.confirm_close_view(closing, cx));
        }
        if self.search.is_open() {
            root = root.child(self.search_palette(cx));
        }
        if let Some(view) = &self.diagnostics {
            root = root.child(self.diagnostic_overlay(view.clone(), cx));
        }
        if let Some(view) = &self.settings {
            root = root.child(self.settings_overlay(view.clone(), cx));
        }
        if let Some(form) = &self.layout.worktree_form {
            root = root.child(self.worktree_dialog(form, cx));
        }
        self.root_handlers(root, cx)
    }
}

#[cfg(test)]
mod cut_off_tests {
    use super::Workbench;

    /// The strip stopped promising once starting a host failed (197015bb); the status bar
    /// under it went on saying 「后台断开，正在重连」.
    #[test]
    fn a_failed_host_start_stops_the_strip_and_the_bar_promising() {
        let (strip, bar) = Workbench::cut_off_words(true);
        let (trying_strip, trying_bar) = Workbench::cut_off_words(false);
        assert_ne!(strip, trying_strip);
        assert_ne!(bar, trying_bar, "the bar still says it is reconnecting");
    }
}
