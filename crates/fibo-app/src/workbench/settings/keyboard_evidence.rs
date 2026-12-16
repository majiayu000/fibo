//! State readback for the isolated KeyboardWalk window.
use super::*;
use serde_json::json;
use std::collections::BTreeMap;
const TEST_RELAY: &str = "https://fixture.invalid";

impl Workbench {
    pub(crate) fn visual_region(&self, window: &Window, cx: &gpui::App) -> &'static str {
        if self.settings.is_some() {
            "settings"
        } else if self.search.is_open() {
            "palette"
        } else if self.regions.settings.is_focused(window) {
            "gear"
        } else if self.regions.status.group.is_focused(window) {
            "status-container"
        } else if self.regions.status.group.contains_focused(window, cx) {
            if self.statusbar == Some(super::super::statusbar::StatusPop::Sessions) {
                "sessions"
            } else {
                "status"
            }
        } else if self.regions.sidebar.contains_focused(window, cx) {
            "sidebar"
        } else if self.visual_pane_has_keyboard(window, cx) {
            "terminal"
        } else {
            "other"
        }
    }

    /// Mount the actual panel with a local receiver for changes that would
    /// otherwise request notifications or configure a relay on a live host.
    pub(crate) fn visual_keyboard_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl FnOnce() + use<> {
        let fixture =
            fibo_core::plugin::installed("keyboard-fixture").expect("KeyboardWalk fixture");
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert_eq!(
            fixture.dir,
            home.join(".config/fibo/plugins/keyboard-fixture")
        );
        cx.set_global(crate::update::Updates {
            bundle: Some(home.join("Fixture.app")),
            current: fibo_core::update::Version::parse(env!("CARGO_PKG_VERSION")).unwrap(),
            auto: false,
            phase: crate::update::Phase::Idle,
        });
        let settings = cx.new(|cx| {
            let remote = RemoteStatus {
                relay: TEST_RELAY.into(),
                ..Default::default()
            };
            let mut panel = SettingsView::new(Settings::default(), false, None, remote, cx);
            panel.keyboard_switches = Some(Default::default());
            panel
        });
        let received = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = received.clone();
        cx.subscribe(&settings, move |_, settings, action, cx| {
            settings.update(cx, |panel, cx| {
                let record = match action {
                    SettingsAction::Change(change) => {
                        panel.values = panel.values.changed(*change).unwrap();
                        json!(["change", panel.values])
                    }
                    SettingsAction::Remote {
                        enabled,
                        relay,
                        key,
                        also,
                    } => {
                        panel.remote.enabled = *enabled;
                        json!(["remote", enabled, relay, key, also])
                    }
                    SettingsAction::PluginsChanged => json!(["plugins"]),
                    _ => panic!("unexpected action in isolated keyboard fixture"),
                };
                log.borrow_mut().push(record);
                cx.notify();
            });
        })
        .detach();
        window.focus(&settings.read(cx).focus.clone(), cx);
        self.settings = Some(settings);
        cx.notify();
        move || {
            assert_eq!(
                *received.borrow(),
                vec![
                    json!([
                        "change",
                        Settings {
                            notifications: true,
                            ..Settings::default()
                        }
                    ]),
                    json!(["change", Settings::default()]),
                    json!([
                        "change",
                        Settings {
                            sound: true,
                            ..Settings::default()
                        }
                    ]),
                    json!(["change", Settings::default()]),
                    json!(["remote", true, TEST_RELAY, null, null]),
                    json!(["remote", false, TEST_RELAY, null, null]),
                    json!(["plugins"]),
                    json!(["plugins"]),
                ]
            );
        }
    }

    pub(crate) fn visual_settings_keyboard_state(
        &self,
        window: &Window,
        cx: &gpui::App,
    ) -> (String, BTreeMap<String, bool>) {
        let panel = self.settings.as_ref().unwrap().read(cx);
        let focused = panel
            .control_focus
            .borrow()
            .iter()
            .find(|(_, focus)| focus.is_focused(window))
            .map(|(id, _)| id.to_string())
            .unwrap_or_default();
        let switches = panel.keyboard_switches.as_ref().unwrap().borrow().clone();
        (focused, switches)
    }
}
