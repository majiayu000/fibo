//! 设置 › 通用: the default Agent, the Agents' hooks (`hooks.rs`), tidying old sessions and
//! the sidebar.
use super::*;

impl SettingsView {
    pub(super) fn general_page(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let mut start = Vec::new();
        if self.shows(Page::General, t!("默认 Agent"), cx) {
            start.push(
                self.row(
                    true,
                    t!("默认 Agent"),
                    t!("新建待办和未指定 Agent 时用它"),
                    self.default_agent_picker(cx),
                )
                .into_any_element(),
            );
        }
        if self.shows(Page::General, t!("语言"), cx) {
            start.push(self.language_row(start.is_empty(), cx).into_any_element());
        }
        let mut tidy = Vec::new();
        for (away, title, note, options, selected) in [
            (
                true,
                t!("回来时显示总览"),
                t!("离开窗口超过这段时间，回来先看各会话进展"),
                &[5, 15, 30, 60][..],
                self.values.away_minutes,
            ),
            (
                false,
                t!("旧会话收起时间"),
                t!("已关闭的会话过了这段时间从侧栏收起，历史仍保留"),
                &[1, 3, 7, 14][..],
                self.values.stale_days,
            ),
        ] {
            if !self.shows(Page::General, title, cx) {
                continue;
            }
            // Show an existing custom value even when it is not one of the presets.
            let mut numbers = options.to_vec();
            if !numbers.contains(&selected) {
                numbers.push(selected);
                numbers.sort_unstable();
            }
            let mut choices = segments();
            for value in numbers {
                let text = if away {
                    t!("{value} 分钟", value)
                } else {
                    t!("{value} 天", value)
                };
                let change = if away {
                    Setting::AwayMinutes {
                        seen: selected,
                        value,
                    }
                } else {
                    Setting::StaleDays {
                        seen: selected,
                        value,
                    }
                };
                choices = choices.child(
                    segment(format!("{away}-{value}"), text, value == selected)
                        .on_click(cx.listener(move |this, _, _, cx| this.change(cx, change))),
                );
            }
            tidy.push(
                self.row(tidy.is_empty(), title, note, choices)
                    .into_any_element(),
            );
        }
        let mut power = Vec::new();
        if self.can_keep_awake && self.shows(Page::General, t!("等你时保持唤醒"), cx) {
            let seen = self.values.keep_awake;
            let change = Setting::KeepAwake { seen, value: !seen };
            let toggle = self
                .switch("keep-awake-toggle", seen, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.change(cx, change)));
            power.push(
                self.row(
                    true,
                    t!("等你时保持唤醒"),
                    t!("接着电源时，有会话在等你（每次最多 2 小时），或勾选的自动接着做、到期开工在 6 小时内，后台所在的电脑就不会因为没人碰而睡眠。屏幕照常熄灭，合上盖子仍会睡眠"),
                    toggle,
                )
                .into_any_element(),
            );
        }
        let mut sidebar = Vec::new();
        if self.shows(Page::General, t!("偷看浮层"), cx) {
            let on = crate::ui::peek::enabled(cx);
            let toggle =
                self.switch("peek-toggle", on, cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.text_error = crate::ui::peek::choose(!on, cx).err();
                        cx.notify();
                    }));
            sidebar.push(
                self.row(
                    true,
                    t!("偷看浮层"),
                    t!("左栏点开不在当前标签的会话时，先浮出它的实时画面；关掉则直接切过去"),
                    toggle,
                )
                .into_any_element(),
            );
        }
        let mut github = Vec::new();
        if self.shows(Page::General, t!("查 PR 和 CI 状态"), cx) {
            let on = crate::ui::pr_checks::enabled(cx);
            let toggle = self
                .switch("pr-status-toggle", on, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.text_error = crate::ui::pr_checks::choose(!on, cx).err();
                    cx.notify();
                }));
            github.push(
                self.row(
                    true,
                    t!("查 PR 和 CI 状态"),
                    t!("查看看板卡片、打开详情或悬停在侧栏会话上时，用会话所在电脑的 gh 查询 GitHub。每台电脑的每个目录每分钟最多查一次。"),
                    toggle,
                )
                .into_any_element(),
            );
        }
        let diagnostics = self.diagnostics_rows(cx);
        let hooks = self.hook_card(cx);
        self.cards(vec![
            (t!("启动"), start),
            ("Agent Hook", hooks),
            (t!("会话整理"), tidy),
            (t!("电源"), power),
            (t!("侧栏"), sidebar),
            ("GitHub", github),
            (t!("诊断"), diagnostics),
        ])
    }
    /// 诊断: 详细日志, and where the window's and the host's logs are, to attach to a report.
    fn diagnostics_rows(&mut self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let mut rows = Vec::new();
        if self.shows(Page::General, t!("详细日志"), cx) {
            let on = crate::ui::verbose_log::enabled(cx);
            let toggle = self
                .switch("verbose-log-toggle", on, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.text_error = crate::ui::verbose_log::choose(!on, cx).err();
                    if this.text_error.is_none() {
                        cx.emit(SettingsAction::VerboseLog(!on));
                    }
                    cx.notify();
                }));
            rows.push(
                self.row(
                    true,
                    t!("详细日志"),
                    t!(
                        "这台电脑的窗口和后台也记下调试信息。排查问题时打开，平时关着：日志会长得快"
                    ),
                    toggle,
                )
                .into_any_element(),
            );
        }
        if self.shows(Page::General, t!("日志文件"), cx) {
            let window_logs = fibo_platform::dirs::logs();
            let buttons = div()
                .flex()
                .gap(px(T::S8))
                .when_some(window_logs, |d, dir| {
                    d.child(
                        secondary("show-app-log", t!("窗口日志"))
                            .on_click(move |_, _, cx| cx.reveal_path(&dir)),
                    )
                })
                .when_some(self.host_log.clone(), |d, path| {
                    d.child(
                        secondary("show-host-log", t!("后台日志"))
                            .on_click(move |_, _, cx| cx.reveal_path(&path)),
                    )
                })
                .child(secondary("export-diagnostics", t!("导出诊断包")).on_click(
                    cx.listener(|_, _, _, cx| cx.emit(SettingsAction::ExportDiagnostics)),
                ));
            rows.push(
                self.row(
                    rows.is_empty(),
                    t!("日志文件"),
                    t!("报告问题时把它们一起附上。导出诊断包会收齐这里和已打开的其他电脑的日志，密钥先去掉"),
                    buttons,
                )
                .into_any_element(),
            );
        }
        rows
    }
    fn default_agent_picker(&self, cx: &Context<Self>) -> gpui::Div {
        let selected = self.values.default_agent;
        div()
            .relative()
            .child(
                secondary("default-agent", self.agent_host.agent_name(selected))
                    .w(px(T::SETTINGS_AGENT_WIDTH))
                    .justify_between()
                    .child("▾")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.agent_menu = if this.agent_menu.is_some() {
                            None
                        } else {
                            Some((selected, selected))
                        };
                        if let Some((_, agent)) = this.agent_menu
                            && let Some(ix) =
                                this.agent_host.agents().iter().position(|a| *a == agent)
                        {
                            this.agent_scroll.scroll_to_item(ix);
                        }
                        window.focus(&this.focus, cx);
                        cx.notify();
                    })),
            )
            .when_some(self.agent_menu, |d, (seen, highlighted)| {
                d.child(
                    gpui::deferred(
                        gpui::anchored()
                            .position_mode(gpui::AnchoredPositionMode::Local)
                            .position(gpui::point(px(0.), px(T::S4)))
                            .snap_to_window_with_margin(px(T::S8))
                            .child(
                                div()
                                    .when(self.agent_scroll.bounds_for_item(0).is_none(), |d| {
                                        let scroll = self.agent_scroll.clone();
                                        let view = cx.entity_id();
                                        let ix = self
                                            .agent_host
                                            .agents()
                                            .iter()
                                            .position(|a| *a == highlighted)
                                            .unwrap_or(0);
                                        // A new ScrollHandle has no viewport until prepaint.
                                        // Reveal the saved choice once that first layout exists.
                                        d.on_children_prepainted(move |_, window, _| {
                                            scroll.scroll_to_item(ix);
                                            window.on_next_frame(move |_, cx| cx.notify(view));
                                        })
                                    })
                                    .id("default-agent-menu")
                                    .track_scroll(&self.agent_scroll)
                                    .w(px(T::SETTINGS_AGENT_WIDTH))
                                    .max_h(px(T::SETTINGS_AGENT_MENU_HEIGHT))
                                    .overflow_y_scroll()
                                    .p(px(T::S4))
                                    .bg(T::color(T::popover()))
                                    .border(px(T::BORDER_WIDTH))
                                    .border_color(T::color(T::control()))
                                    .rounded(px(T::CONTROL_RADIUS))
                                    .shadow_lg()
                                    .occlude()
                                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                        this.agent_menu = None;
                                        cx.stop_propagation();
                                        cx.notify();
                                    }))
                                    .children(self.agent_host.agents().into_iter().map(|agent| {
                                        let change = Setting::DefaultAgent { seen, value: agent };
                                        let name = self.agent_host.agent_name(agent);
                                        button(format!("agent-{name}"), name)
                                            .w_full()
                                            .justify_between()
                                            .when(agent == highlighted, |d| {
                                                d.bg(T::color(T::button_hover()))
                                            })
                                            .child(if agent == selected { "✓" } else { "" })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.agent_menu = None;
                                                this.change(cx, change);
                                                cx.notify();
                                            }))
                                    })),
                            ),
                    )
                    .with_priority(3),
                )
            })
    }

    /// Keep menu keys inside settings; Esc dismisses only the open picker.
    pub(super) fn agent_menu_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some((seen, highlighted)) = self.agent_menu else {
            return;
        };
        match key {
            "escape" => self.agent_menu = None,
            "enter" | "space" => {
                self.agent_menu = None;
                if self.agent_host.has_agent(highlighted) {
                    self.change(
                        cx,
                        Setting::DefaultAgent {
                            seen,
                            value: highlighted,
                        },
                    );
                }
            }
            "up" | "down" => {
                let agents = self.agent_host.agents();
                if agents.is_empty() {
                    return;
                }
                let i = agents.iter().position(|a| *a == highlighted).unwrap_or(0);
                let next = if key == "down" {
                    (i + 1) % agents.len()
                } else {
                    (i + agents.len() - 1) % agents.len()
                };
                self.agent_menu = Some((seen, agents[next]));
                self.agent_scroll.scroll_to_item(next);
            }
            _ => {}
        }
        cx.notify();
    }

    /// 语言: follow the system, or Chinese or English whatever it says. Each language is named
    /// in itself, so a reader who cannot read the other one still finds theirs.
    fn language_row(&self, first: bool, cx: &Context<Self>) -> gpui::Div {
        use fibo_core::i18n::Choice;
        let chosen = crate::ui::language::saved();
        let mut choices = segments();
        for choice in Choice::ALL {
            let text = match choice {
                Choice::Auto => t!("跟随系统"),
                Choice::Zh => not_ui!("中文"),
                Choice::En => "English",
            };
            choices = choices.child(
                segment(format!("lang-{}", choice.key()), text, choice == chosen).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.text_error = crate::ui::language::choose(choice).err();
                        crate::set_menus(cx);
                        window.refresh();
                        cx.refresh_windows();
                        cx.notify();
                    }),
                ),
            );
        }
        self.row(
            first,
            t!("语言"),
            t!("跟随系统时，中文系统用中文，其他语言用英文"),
            choices,
        )
    }
}
