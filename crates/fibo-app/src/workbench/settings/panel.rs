//! 设置's panel: the nav column and the page beside it, and how the workbench opens it.
use super::*;

#[cfg(feature = "visual-test")]
static DRAWS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "visual-test")]
        if let Some(states) = &self.keyboard_switches {
            states.borrow_mut().clear();
        }
        #[cfg(feature = "visual-test")]
        DRAWS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let searching = !self.query(cx).is_empty();
        if !self.market.loaded()
            && if searching {
                self.page_matches(Page::Plugins, cx)
            } else {
                self.page == Page::Plugins
            }
        {
            let scroll = self.market.scroll.clone();
            self.market = plugins::Market::read(self.plugin_owner.is_none(), cx);
            self.market.scroll = scroll;
            self.read_there(false, cx);
        }
        let body = self.body(cx);
        let (title, description) = if searching {
            (t!("搜索结果"), t!("在所有分类中查找。"))
        } else {
            (self.page.label(), self.page.description())
        };
        div()
            .id("settings-panel")
            .w(px(T::SETTINGS_WIDTH))
            .max_w_full()
            .h(px(PANEL_HEIGHT))
            .max_h_full()
            .flex()
            .overflow_hidden()
            .rounded(px(T::POPOVER_RADIUS))
            .bg(T::color(T::panel()))
            .border(px(T::BORDER_WIDTH))
            .border_color(T::color(T::control()))
            .text_color(T::color(T::body()))
            .shadow_lg()
            .tab_index(1)
            .tab_group()
            .track_focus(&self.focus)
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    if this.agent_menu.is_some() {
                        this.agent_menu_key(&event.keystroke.key, cx);
                        cx.stop_propagation();
                        window.prevent_default();
                    } else if this.recording.is_some() {
                        this.key(&event.keystroke, cx);
                        cx.stop_propagation();
                        window.prevent_default();
                    } else if event.keystroke.key == "escape"
                        || matches!(
                            keymap::action(&event.keystroke, cx),
                            Some(Action::Close | Action::Settings)
                        )
                    {
                        cx.emit(SettingsAction::Close);
                        cx.stop_propagation();
                        window.prevent_default();
                    } else if event.keystroke.key == "tab"
                        && !event.keystroke.modifiers.control
                        && !event.keystroke.modifiers.alt
                        && !event.keystroke.modifiers.platform
                        && !event.keystroke.modifiers.function
                    {
                        this.step_settings_focus(event.keystroke.modifiers.shift, window, cx);
                        cx.stop_propagation();
                        window.prevent_default();
                    } else if this.focus.is_focused(window) {
                        // Settings never forward a shortcut to a terminal behind the panel;
                        // a field holding the focus gets its keys.
                        cx.stop_propagation();
                    }
                }),
            )
            .on_key_down(|event: &gpui::KeyDownEvent, _, cx| {
                if crate::keymap::command_key(&event.keystroke.modifiers) {
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .w(px(NAV_WIDTH))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .bg(T::color(T::app()))
                    .border_r(px(T::BORDER_WIDTH))
                    .border_color(T::color(T::border()))
                    .child(
                        div()
                            .px(px(T::S16))
                            .pt(px(T::S20))
                            .pb(px(T::S12))
                            .text_size(px(T::TITLE))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(T::color(T::primary()))
                            .child(t!("设置")),
                    )
                    .child(
                        div()
                            .px(px(T::S12))
                            .pb(px(T::S12))
                            .child(self.query.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .px(px(T::S8))
                            .flex()
                            .flex_col()
                            .gap(px(T::S2))
                            .children(
                                Page::ALL
                                    .into_iter()
                                    .map(|page| self.nav_item(page, searching, cx)),
                            ),
                    )
                    .child(
                        div()
                            .px(px(T::S16))
                            .py(px(T::S14))
                            .border_t(px(T::BORDER_WIDTH))
                            .border_color(T::color(T::border()))
                            .child(self.status()),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px(px(T::S20 + T::S8))
                            .pt(px(T::S20))
                            .pb(px(T::S4))
                            .flex()
                            .items_start()
                            .gap(px(T::S12))
                            .child(
                                div()
                                    .flex_1()
                                    // Lets a long description (English) wrap, not run past the close button.
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(T::S4))
                                    .child(
                                        div()
                                            .text_size(px(T::TITLE))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(T::color(T::primary()))
                                            .child(title),
                                    )
                                    .child(label(description)),
                            )
                            .child(
                                button("settings-close", "✕")
                                    .aria_label(t!("关闭设置"))
                                    .track_focus(&self.close_focus)
                                    .focus_visible(focus_ring)
                                    .w(px(T::ROW))
                                    .text_color(T::color(T::secondary()))
                                    .on_click(
                                        cx.listener(|_, _, _, cx| cx.emit(SettingsAction::Close)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("settings-body")
                            .track_scroll(&self.market.scroll)
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(T::S20 + T::S8))
                            .pb(px(T::S20 + T::S8))
                            .child(body),
                    ),
            )
    }
}

impl SettingsView {
    pub(super) fn machine_owner(&self, cx: &gpui::App) -> Option<Entity<Workbench>> {
        self.machine_owner
            .as_ref()?
            .upgrade()
            .filter(|w| !w.read(cx).host.attached())
    }
    fn step_settings_focus(&self, previous: bool, window: &mut Window, cx: &mut Context<Self>) {
        // GPUI orders the group with other window controls. Wrap inside the panel.
        if previous {
            window.focus_prev(cx);
            if !self.focus.contains_focused(window, cx) {
                window.focus(&self.close_focus, cx);
            }
        } else {
            window.focus_next(cx);
            if !self.focus.contains_focused(window, cx) {
                window.focus(&self.focus, cx);
                window.focus_next(cx);
            }
        }
        *self.reveal_control.borrow_mut() = window.focused(cx);
        cx.notify();
    }
}

impl Workbench {
    pub(crate) fn show_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shortcut(crate::keymap::Action::Settings, window, cx);
    }
    pub(in crate::workbench) fn open_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = &self.settings {
            window.focus(&view.read(cx).focus.clone(), cx);
            return;
        }
        self.search.hide();
        let values = self.workspace.settings.clone();
        let socket_dir = self.store.socket().parent().map(Path::to_path_buf);
        let remote = self.store.recognition().remote.clone();
        let machine_owner = if self.hosts.embedded {
            // The outer workbench may still be handling the shortcut. Read it only
            // when rendering the panel or dispatching a machine action.
            window.root::<Self>().flatten().map(|w| w.downgrade())
        } else {
            (!self.host.attached()).then(|| cx.weak_entity())
        };
        let workbench = cx.weak_entity();
        let view = cx.new(|cx| {
            let mut view = SettingsView::new(values, socket_dir, remote, cx);
            view.machine_owner = machine_owner;
            view.agent_host = self.host.clone();
            view.host_log = self
                .host
                .local_runtime(self.store.socket())
                .map(|dir| dir.join("host.log"))
                .filter(|path| path.is_file());
            view.can_keep_awake = self.store.recognition().keep_awake.is_some();
            view.plugin_owner = self.host.attached().then(|| plugins::Owner {
                name: self.host.name(),
                socket: self.store.socket().to_owned(),
                instance: self.store.instance().unwrap_or_default().to_owned(),
            });
            if view.plugin_owner.is_none() {
                view.reload_after_close = Some(std::rc::Rc::new(move |cx| {
                    let _ = workbench.update(cx, |this, cx| {
                        fibo_core::plugin::reload();
                        crate::ui::themes::reload(cx);
                        this.settings_plugins_changed(cx);
                    });
                }));
            }
            view
        });
        let workbench = cx.weak_entity();
        gpui::App::subscribe(cx, &view, move |view, action: &SettingsAction, cx| {
            let owner = match action {
                SettingsAction::PairBack(_) | SettingsAction::MachinesChanged => {
                    view.read(cx).machine_owner(cx)
                }
                _ => workbench.upgrade(),
            };
            if let Some(owner) = owner {
                owner.update(cx, |this, cx| this.settings_action(view, action, cx));
            }
        })
        .detach();
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        self.settings = Some(view);
        cx.notify();
    }
    fn settings_action(
        &mut self,
        view: Entity<SettingsView>,
        action: &SettingsAction,
        cx: &mut Context<Self>,
    ) {
        match action {
            SettingsAction::Close => self.close_settings(cx),
            SettingsAction::HooksChanged => self.read_hooks(cx),
            SettingsAction::PairBack(host) => self.pair_back(host.clone(), view, cx),
            SettingsAction::ExportDiagnostics => self.export_diagnostics(cx),
            SettingsAction::VerboseLog(on) => {
                crate::app_log::tell_own_host(self.host.local_runtime(self.store.socket()), *on);
            }
            SettingsAction::MachinesChanged => {
                // The list as the file now has it; machines new to it are reached next frame.
                self.reload_machines(cx);
                cx.notify();
            }
            SettingsAction::PluginsChanged => self.settings_plugins_changed(cx),
            SettingsAction::PreviewComplete(effect) => {
                if self.preview_complete(*effect, cx) {
                    self.close_settings(cx);
                } else {
                    view.update(cx, |v, cx| {
                        v.text_error = Some(t!("先打开一个终端窗格，再回来试播").into());
                        cx.notify();
                    });
                    cx.notify();
                }
            }
            SettingsAction::Change(change) => {
                let id = self.edit_named(Edit::SetSetting(*change), cx);
                view.update(cx, |v, cx| {
                    v.start_setting(id, *change);
                    cx.notify();
                });
            }
            SettingsAction::Remote {
                enabled,
                relay,
                key,
                also,
            } => self.request(
                Request::RemoteConfigure {
                    enabled: *enabled,
                    relay: relay.clone(),
                    key: key.clone(),
                    also: also.clone(),
                },
                cx,
            ),
        }
    }
    fn settings_plugins_changed(&mut self, cx: &mut Context<Self>) {
        self.plugins_read_again(cx);
        self.request(Request::ReloadPlugins, cx);
        cx.notify();
    }
    pub(in crate::workbench) fn refresh_remote_settings(
        &self,
        remote: &RemoteStatus,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = &self.settings {
            view.update(cx, |v, cx| {
                v.remote.clone_from(remote);
                cx.notify();
            });
        }
        // Embedded panels read local pairings for 其他电脑, and their own relay for 连接.
        for (_, workbench) in &self.hosts.views {
            if let Some(panel) = &workbench.read(cx).settings {
                let id = panel.entity_id();
                gpui::App::notify(cx, id);
            }
        }
    }
    pub(in crate::workbench) fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings = None;
        self.restore_shown_focus(cx);
        cx.notify();
    }
    /// Opens settings on one page, as the sidebar's 「提醒」 does for notifications.
    pub(in crate::workbench) fn show_settings_page(
        &mut self,
        page: Page,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_settings(window, cx);
        if let Some(view) = self.shown_workbench(cx).settings.clone() {
            view.update(cx, |v, cx| {
                v.page = page;
                cx.notify();
            });
        }
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub(crate) fn visual_settings_draws() -> usize {
        DRAWS.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn visual_preview_complete(&self, cx: &mut Context<Self>) {
        self.settings.as_ref().unwrap().update(cx, |_, cx| {
            cx.emit(SettingsAction::PreviewComplete(None));
        });
    }

    pub(crate) fn visual_settings_page_name(&self, cx: &gpui::App) -> &'static str {
        self.settings.as_ref().unwrap().read(cx).page.label()
    }
    pub(crate) fn visual_settings_values(&self) -> Settings {
        self.workspace.settings.clone()
    }
    pub(crate) fn visual_agent_save_state(&self) -> (Agent, bool) {
        (self.workspace.settings.default_agent, self.store.busy())
    }
    pub(crate) fn visual_settings_query(&self, cx: &gpui::App) -> Entity<Field> {
        self.settings.as_ref().unwrap().read(cx).query.clone()
    }
    /// The page labels in nav order, for a tour that shows each in turn.
    pub(crate) fn visual_settings_pages() -> Vec<&'static str> {
        Page::ALL.into_iter().map(Page::label).collect()
    }
    pub(crate) fn visual_settings_close(&mut self, cx: &mut Context<Self>) {
        self.settings = None;
        cx.notify();
    }
    pub(crate) fn visual_agent_menu_open(&self, cx: &gpui::App) -> bool {
        self.settings
            .as_ref()
            .is_some_and(|s| s.read(cx).agent_menu.is_some())
    }
    pub(crate) fn visual_agent_menu_scroll(
        &self,
        cx: &gpui::App,
    ) -> (gpui::ScrollHandle, Option<Agent>) {
        let settings = self.settings.as_ref().unwrap().read(cx);
        (
            settings.agent_scroll.clone(),
            settings.agent_menu.map(|(_, agent)| agent),
        )
    }
    pub(crate) fn visual_settings_plugins_loaded(&self, cx: &gpui::App) -> bool {
        self.settings
            .as_ref()
            .is_some_and(|v| v.read(cx).market.loaded())
    }
    pub(crate) fn visual_settings_open(&self) -> bool {
        self.settings.is_some()
    }
    pub(crate) fn visual_settings_show(&mut self, label: &str, cx: &mut Context<Self>) {
        let view = self.settings.clone().expect("settings open");
        view.update(cx, |v, cx| {
            // Scenes name a page by its Chinese key; a run on an English system (CI) shows
            // the English label, so either is a match.
            let shown = fibo_core::i18n::say(label);
            v.page = (Page::ALL.into_iter())
                .find(|p| p.label() == label || p.label() == shown)
                .unwrap_or_else(|| panic!("no settings page {label:?} ({shown:?})"));
            cx.notify();
        });
    }
}

#[cfg(all(test, debug_assertions, feature = "visual-test"))]
mod keyboard_tests {
    use super::*;
    use gpui::{KeyUpEvent, Keystroke, PlatformInput, TestAppContext, VisualTestContext};
    use std::{cell::RefCell, rc::Rc};

    struct Fixture {
        settings: Entity<SettingsView>,
        outside_focus: gpui::FocusHandle,
    }

    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(
                    div()
                        .id("outside-settings")
                        .track_focus(&self.outside_focus),
                )
                .child(self.settings.clone())
        }
    }

    fn press_space(fixture: &Entity<Fixture>, cx: &mut VisualTestContext) {
        cx.simulate_keystrokes("space");
        fixture.update_in(cx, |_, window, cx| {
            window.dispatch_event(
                PlatformInput::KeyUp(KeyUpEvent {
                    keystroke: Keystroke::parse("space").unwrap(),
                }),
                cx,
            );
        });
    }

    #[gpui::test]
    fn only_the_panels_pending_setting_can_settle_it(cx: &mut TestAppContext) {
        let panel =
            cx.new(|cx| SettingsView::new(Settings::default(), None, Default::default(), cx));
        let id = RequestId::fresh();
        let mut receipt = requests::Receipt {
            id: Some(id.clone()),
            error: None,
            unknown: false,
            sent_at: None,
            applied: None,
            notice: Some("saved, refresh failed".into()),
        };
        panel.update(cx, |v, _| {
            // A launch or a previous panel's edit may already be in flight.
            assert!(v.saving.is_none());
            assert!(!v.finish_setting(&receipt));
            let seen = v.values.sound;
            v.start_setting(id.clone(), Setting::Sound { seen, value: !seen });
            receipt.id = Some(RequestId::fresh());
            assert!(!v.finish_setting(&receipt));
            assert!(v.owns_setting(Some(&id)));
            assert_eq!(v.values.sound, seen);
            receipt.id = Some(id);
            assert!(v.finish_setting(&receipt));
            assert_eq!(v.values.sound, !seen);
            assert_eq!(v.save_note, receipt.notice);
            assert!(v.saving.is_none());
            // A later unrelated receipt cannot erase the warning.
            receipt.notice = None;
            assert!(!v.finish_setting(&receipt));
            assert!(v.save_note.is_some());
        });
    }

    #[gpui::test]
    fn default_agent_menu_keeps_its_opening_value_after_a_refresh(cx: &mut TestAppContext) {
        let settings =
            cx.new(|cx| SettingsView::new(Settings::default(), None, Default::default(), cx));
        let choice = cx.new(|cx| {
            cx.subscribe(&settings, |choice, _, event, _| {
                if let SettingsAction::Change(change) = event {
                    *choice = Some(*change);
                }
            })
            .detach();
            None
        });
        let seen = Agent::default();
        let mut others = Agent::all().into_iter().filter(|agent| *agent != seen);
        let value = others.next().unwrap();
        settings.update(cx, |view, cx| {
            view.agent_menu = Some((seen, value));
            view.values.default_agent = others.next().unwrap();
            view.agent_menu_key("enter", cx);
        });
        let change = choice.read_with(cx, |choice, _| choice.unwrap());
        assert_eq!(change, Setting::DefaultAgent { seen, value });
        assert!(settings.read_with(cx, |view, _| view.values.changed(change).is_err()));
    }

    #[gpui::test]
    fn settings_tab_wraps_and_space_activates_the_focused_switch(cx: &mut TestAppContext) {
        let events = Rc::new(RefCell::new(Vec::new()));
        let (fixture, cx) = cx.add_window_view(|window, cx| {
            let outside_focus = cx.focus_handle().tab_stop(true);
            let settings = cx.new(|cx| {
                let mut settings =
                    SettingsView::new(Settings::default(), None, Default::default(), cx);
                settings.page = Page::Notifications;
                settings
            });
            window.focus(&settings.read(cx).focus.clone(), cx);
            let emitted = events.clone();
            cx.subscribe(&settings, move |_, _, event, _| match event {
                SettingsAction::Change(change) => emitted.borrow_mut().push(Some(*change)),
                SettingsAction::Close => emitted.borrow_mut().push(None),
                _ => {}
            })
            .detach();
            Fixture {
                settings,
                outside_focus,
            }
        });

        // A short test window leaves the sound switch below the viewport.
        let (fixture_width, fixture_height) = (900., 170.);
        cx.simulate_resize(gpui::size(px(fixture_width), px(fixture_height)));
        cx.run_until_parked();
        cx.simulate_keystrokes("shift-tab");
        fixture.update_in(cx, |fixture, window, cx| {
            assert!(fixture.settings.read(cx).close_focus.is_focused(window));
        });
        cx.simulate_keystrokes("tab");
        for _ in 0..Page::ALL.len() {
            cx.simulate_keystrokes("tab");
        }
        fixture.update_in(cx, |fixture, window, cx| {
            let settings = fixture.settings.read(cx);
            assert!(
                settings.control_focus.borrow()[&"notifications-toggle".into()].is_focused(window)
            );
        });

        press_space(&fixture, cx);
        cx.simulate_keystrokes("tab");
        fixture.update_in(cx, |fixture, window, cx| {
            let settings = fixture.settings.read(cx);
            assert!(settings.control_focus.borrow()[&"sound-toggle".into()].is_focused(window));
            assert!(
                settings.market.scroll.offset().y < px(0.),
                "keyboard focus reveals the sound switch in a short settings viewport"
            );
        });
        press_space(&fixture, cx);
        assert_eq!(
            events.borrow().as_slice(),
            [
                Some(Setting::Notifications {
                    seen: false,
                    value: true
                }),
                Some(Setting::Sound {
                    seen: false,
                    value: true
                }),
            ]
        );
        cx.simulate_keystrokes("escape");
        assert_eq!(events.borrow().last(), Some(&None));
    }
}
