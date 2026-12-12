//! Actual GPUI key events and the platform accessibility tree on the visual fixture.
use super::*;
use crate::ui::appearance::{self, Appearance, Mode};

pub(super) fn settings(
    handle: WindowHandle<workbench::Workbench>,
    scene: &str,
    cx: &mut gpui::AsyncApp,
) {
    let (page, scheme) = scene.split_once('-').unwrap();
    let mode = match scheme {
        "light" => Mode::Light,
        "dark" => Mode::Dark,
        _ => panic!("unknown keyboard scene {scene}"),
    };
    cx.update(|app| {
        app.set_global(Appearance {
            mode,
            ..Default::default()
        });
        appearance::apply(app);
    });
    let (target, steps) = match page {
        "Plugins" => (t!("插件"), 1),
        "Sound" => (t!("通知"), 2),
        _ => panic!("unknown keyboard destination {page}"),
    };
    let pages = workbench::Workbench::visual_settings_pages();
    let index = pages.iter().position(|p| *p == target).unwrap();
    for _ in 0..=index {
        press(handle, "tab", cx);
    }
    press(handle, "space", cx);
    assert_eq!(
        handle
            .update(cx, |v, _, a| v.visual_settings_page_name(a))
            .unwrap(),
        target
    );
    for _ in index + 1..pages.len() + steps {
        press(handle, "tab", cx);
    }
}

pub(in crate::harness) fn press(
    handle: WindowHandle<workbench::Workbench>,
    key: &str,
    cx: &mut gpui::AsyncApp,
) {
    use gpui::{InputEvent, KeyDownEvent, KeyUpEvent, Keystroke};
    let keystroke = Keystroke::parse(key).unwrap();
    for event in [
        KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        }
        .to_platform_input(),
        KeyUpEvent { keystroke }.to_platform_input(),
    ] {
        cx.update_window(handle.into(), |_, window, app| {
            window.refresh();
            window.draw(app).clear(app);
            window.dispatch_event(event, app);
        })
        .unwrap();
    }
}

#[cfg(target_os = "macos")]
pub(super) fn snapshot(path: Option<PathBuf>) {
    unsafe extern "C" {
        fn kl_visual_accessibility(path: *const std::ffi::c_char) -> bool;
    }
    let path = path.map(|p| std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap());
    // The renderer and AppKit run on the same main thread. The bridge borrows the path.
    if !unsafe { kl_visual_accessibility(path.as_ref().map_or(std::ptr::null(), |s| s.as_ptr())) } {
        panic!("the fixture window did not publish an AppKit accessibility tree");
    }
}
