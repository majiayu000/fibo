//! MOORING_PAGE_LIST=KeyboardWalk during visual-fixture.py prepare and capture.
//! The only input after the fixture focuses p0 is paired GPUI keyboard events.
use super::*;
use std::collections::BTreeMap;
use workbench::Workbench;
type Panel = (String, BTreeMap<String, bool>);

struct Walk<'a>(WindowHandle<Workbench>, &'a Path);
impl Walk<'_> {
    fn shot(&self, name: &str, cx: &mut gpui::AsyncApp) {
        cx.update_window(self.0.into(), |_, w, a| {
            w.refresh();
            w.draw(a).clear(a);
            w.render_to_image()
                .unwrap()
                .save(self.1.join(format!("keyboard-{name}.png")))
                .unwrap();
        })
        .unwrap();
    }

    fn key(&self, key: &str, cx: &mut gpui::AsyncApp) {
        accessibility::press(self.0, key, cx);
        cx.update_window(self.0.into(), |_, w, app| {
            w.refresh();
            w.draw(app).clear(app);
        })
        .unwrap();
    }

    fn panel(&self, cx: &mut gpui::AsyncApp) -> Panel {
        self.0
            .update(cx, |view, window, cx| {
                view.visual_settings_keyboard_state(window, cx)
            })
            .unwrap()
    }

    fn tab_to(&self, id: &str, cx: &mut gpui::AsyncApp) {
        let mut visited = Vec::new();
        for _ in 0..80 {
            let focus = self.panel(cx).0;
            if focus == id {
                return;
            }
            visited.push(focus);
            self.key("tab", cx);
        }
        panic!("Tab could not reach {id}: {visited:?}");
    }

    fn open(&self, id: &str, cx: &mut gpui::AsyncApp) {
        self.tab_to(id, cx);
        self.key("space", cx);
    }

    fn binary_choices(&self, cx: &mut gpui::AsyncApp) {
        use crate::ui::pinned_ask::{self, PinnedAsk};
        use crate::ui::terminal_text::{self, TerminalText};
        for (id, changed) in [
            (
                "pinned-ask-bar",
                PinnedAsk {
                    bar: false,
                    ..Default::default()
                },
            ),
            (
                "pinned-ask-float",
                PinnedAsk {
                    float: true,
                    ..Default::default()
                },
            ),
            (
                "pinned-ask-button",
                PinnedAsk {
                    button: true,
                    ..Default::default()
                },
            ),
        ] {
            self.open(id, cx);
            assert_eq!(cx.update(|app| pinned_ask::current(app)), changed);
            self.key("space", cx);
            assert_eq!(
                cx.update(|app| pinned_ask::current(app)),
                PinnedAsk::default()
            );
        }
        self.open(t!("终端"), cx);
        for (id, changed) in [
            (
                "ligatures",
                TerminalText {
                    ligatures: true,
                    ..Default::default()
                },
            ),
            (
                "blink",
                TerminalText {
                    cursor_blink: false,
                    ..Default::default()
                },
            ),
            (
                "cursor-guide",
                TerminalText {
                    cursor_guide: true,
                    ..Default::default()
                },
            ),
        ] {
            self.open(&format!("{id}-1"), cx);
            assert_eq!(terminal_text::current(), changed);
            self.open(&format!("{id}-0"), cx);
            assert_eq!(terminal_text::current(), TerminalText::default());
        }
        eprintln!("KeyboardWalk toggled and restored each of six binary choices");
    }

    /// Every rendered switch must remain unchanged except the one Space activated.
    async fn switches(&self, focus: &str, expected: &[(&str, bool)], cx: &mut gpui::AsyncApp) {
        let executor = cx.background_executor().clone();
        let mut states: BTreeMap<_, _> = expected
            .iter()
            .map(|(id, on)| (id.to_string(), *on))
            .collect();
        assert_eq!(self.panel(cx), (focus.to_owned(), states.clone()));
        for &(id, initial) in expected {
            self.tab_to(id, cx);
            for value in [!initial, initial] {
                states.insert(id.to_owned(), value);
                let want = (id.to_owned(), states.clone());
                self.key("space", cx);
                // The installed-plugin switch reloads the registry asynchronously.
                for _ in 0..60 {
                    if self.panel(cx) == want {
                        break;
                    }
                    executor.timer(Duration::from_millis(50)).await;
                }
                assert_eq!(self.panel(cx), want);
                if id == "sound-toggle" && value {
                    use crate::ui::appearance::{self, Appearance, Mode};
                    for (scheme, mode) in [("light", Mode::Light), ("dark", Mode::Dark)] {
                        cx.update(|a| {
                            a.set_global(Appearance {
                                mode,
                                ..Default::default()
                            });
                            appearance::apply(a);
                        });
                        self.shot(&format!("sound-on-{scheme}"), cx);
                        assert_eq!(self.panel(cx), want);
                    }
                }
            }
            eprintln!("KeyboardWalk {id}: Space toggled and restored");
        }
    }
}

/// Space verifies the action at each end, including when the gear is hidden.
pub(super) fn footer(handle: WindowHandle<Workbench>, directory: &Path, cx: &mut gpui::AsyncApp) {
    let walk = Walk(handle, directory);
    handle
        .update(cx, |view, window, app| {
            view.visual_focus_terminal("p0", window, app)
        })
        .unwrap();
    for folded in [false, true] {
        if folded {
            walk.key("cmd-b", cx);
        }
        for (back, forward) in [("left", "right"), ("shift-tab", "tab")] {
            let entry = if folded { "status-container" } else { "gear" };
            let front = if folded { "status" } else { "gear" };
            let mut route = Vec::new();
            for key in ["ctrl-shift-tab", back, forward, back, "space", "escape"] {
                walk.key(key, cx);
                route.push(handle.update(cx, |v, w, a| v.visual_region(w, a)).unwrap());
            }
            assert_eq!(
                route,
                [entry, "status", front, "status", "palette", "terminal"],
                "folded={folded}, {back}"
            );
            let mut route = Vec::new();
            for key in ["ctrl-shift-tab", forward, "space", "escape", "escape"] {
                walk.key(key, cx);
                route.push(handle.update(cx, |v, w, a| v.visual_region(w, a)).unwrap());
            }
            assert_eq!(
                route,
                [entry, "status", "sessions", "status", "terminal"],
                "folded={folded}, {forward}"
            );
            eprintln!(
                "FooterWalk folded={folded}: {back} and {forward} opened the palette and session list"
            );
        }
    }
    walk.key("cmd-b", cx);
    eprintln!("FooterWalk PASS");
}

pub(super) async fn run(
    handle: WindowHandle<Workbench>,
    directory: &Path,
    cx: &mut gpui::AsyncApp,
) {
    let walk = Walk(handle, directory);
    let region = |cx: &mut gpui::AsyncApp| {
        handle
            .update(cx, |view, window, app| view.visual_region(window, app))
            .unwrap()
    };
    handle
        .update(cx, |view, window, app| {
            view.visual_focus_terminal("p0", window, app)
        })
        .unwrap();
    walk.key("tab", cx);
    let path = PathBuf::from(std::env::var_os("HOME").unwrap()).join("fixture-tab");
    let executor = cx.background_executor().clone();
    for _ in 0..60 {
        if std::fs::read(&path).ok().as_deref() == Some(b"\t") {
            break;
        }
        executor.timer(Duration::from_millis(50)).await;
    }
    assert_eq!(
        (region(cx), std::fs::read(&path).unwrap()),
        ("terminal", vec![9])
    );
    let mut route = Vec::new();
    for key in [
        "ctrl-tab",
        "ctrl-tab",
        "right",
        "space",
        "escape",
        "left",
        "ctrl-tab",
        "ctrl-shift-tab",
        "space",
    ] {
        walk.key(key, cx);
        route.push(region(cx));
    }
    assert_eq!(
        route,
        [
            "sidebar", "gear", "status", "sessions", "status", "gear", "terminal", "gear",
            "settings"
        ]
    );
    eprintln!("KeyboardWalk PTY byte 9 and regions {route:?}");

    // Same panel, with a local change listener so the walk cannot contact a
    // real relay or request notification permission.
    let check_actions = handle
        .update(cx, |view, window, app| {
            view.visual_keyboard_panel(window, app)
        })
        .unwrap();
    walk.open(t!("通用"), cx);
    walk.switches(
        t!("通用"),
        &[
            ("peek-toggle", false),
            ("pr-status-toggle", false),
            ("hook-hint-toggle", true),
        ],
        cx,
    )
    .await;
    walk.open(t!("外观"), cx);
    walk.switches(t!("外观"), &[("running-spin", false)], cx)
        .await;
    walk.binary_choices(cx);
    walk.open(t!("通知"), cx);
    walk.switches(
        t!("通知"),
        &[("notifications-toggle", false), ("sound-toggle", false)],
        cx,
    )
    .await;
    walk.open(t!("手机与远程"), cx);
    walk.switches(t!("手机与远程"), &[("remote-on", false)], cx)
        .await;
    walk.open(t!("关于"), cx);
    walk.switches(t!("关于"), &[("update-auto", false)], cx)
        .await;
    walk.open(t!("插件"), cx);
    walk.open("plugin-tab-installed", cx);
    walk.switches(
        "plugin-tab-installed",
        &[("plugin-switch-keyboard-fixture", true)],
        cx,
    )
    .await;
    walk.open("plugin-row-keyboard-fixture", cx);
    walk.switches(
        "plugin-back",
        &[
            ("plugin-option-keyboard-fixture-enabled", false),
            ("action-switch-keyboard-action", true),
        ],
        cx,
    )
    .await;
    walk.open("plugin-back", cx);
    assert_eq!(
        walk.panel(cx),
        (
            "plugin-tab-installed".into(),
            BTreeMap::from([("plugin-switch-keyboard-fixture".into(), true)])
        )
    );
    walk.open("plugin-tab-discover", cx);
    let effects = fibo_core::plugin_category::Category::Effects.label();
    walk.open(&format!("plugin-cat-{effects}"), cx);
    walk.tab_to("complete-draw", cx);
    walk.shot("revealed-draw", cx);
    walk.key("space", cx);
    walk.switches("face-scramble", &[("face-scramble", false)], cx)
        .await;
    walk.open("face-cancel", cx);
    assert_eq!(
        walk.panel(cx),
        ("plugin-tab-discover".into(), BTreeMap::new())
    );
    check_actions();
    eprintln!("KeyboardWalk PASS");
}
