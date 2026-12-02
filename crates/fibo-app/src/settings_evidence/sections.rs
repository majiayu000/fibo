//! Native settings page navigation and first-use loading.
use super::*;

pub(super) async fn run(
    phase: &str,
    handle: WindowHandle<workbench::Workbench>,
    shot: impl Fn(&str, &mut gpui::AsyncApp),
    nav: impl Fn(&str, &mut gpui::AsyncApp),
    cx: &mut gpui::AsyncApp,
) {
    let executor = cx.background_executor().clone();
    let wait = move |ms| executor.timer(Duration::from_millis(ms));
    if phase == "sections" {
        let started = |cx: &mut gpui::AsyncApp| {
            handle
                .update(cx, |v, _, a| v.visual_settings_started(a))
                .unwrap()
        };
        let relay = |cx: &mut gpui::AsyncApp| {
            handle
                .update(cx, |v, _, a| v.visual_settings_relay(a))
                .unwrap()
        };
        shot("general", cx);
        assert_eq!(
            started(cx),
            (true, false),
            "General starts only the hook check"
        );
        let query = handle
            .update(cx, |v, _, a| v.visual_settings_query(a))
            .unwrap();
        query.update(cx, |v, cx| {
            v.set_text(fibo_core::i18n::say("其他电脑"));
            cx.notify();
        });
        shot("remote-search", cx);
        assert_eq!(
            started(cx),
            (true, true),
            "search can reveal and initialize the remote page"
        );
        relay(cx).unwrap().update(cx, |v, cx| {
            v.set_text("https://draft.example");
            cx.notify();
        });
        nav("通用", cx);
        shot("general-again", cx);
        nav("手机与远程", cx);
        shot("remote-draft", cx);
        let page = handle
            .update(cx, |v, _, a| v.visual_settings_page_name(a))
            .unwrap();
        assert_eq!(page, fibo_core::i18n::say("手机与远程"));
        assert_eq!(
            relay(cx).unwrap().read_with(cx, |v, _| v.text.clone()),
            "https://draft.example"
        );

        handle
            .update(cx, |v, w, cx| {
                v.visual_settings_close(cx);
                v.show_settings(w, cx);
                v.visual_settings_show("手机与远程", cx);
            })
            .unwrap();
        shot("remote-first", cx);
        assert_eq!(
            started(cx),
            (false, true),
            "directly opening the remote page does not start hooks"
        );
        assert_ne!(
            relay(cx).unwrap().read_with(cx, |v, _| v.text.clone()),
            "https://draft.example"
        );
        eprintln!("settings sections PASS");
        cx.update(|a| a.quit());
        return;
    }
    // Every page in light and dark, for looking at the layout; changes nothing saved.
    if phase == "tour" {
        for (scheme, look) in [
            ("light", crate::ui::appearance::Mode::Light),
            ("dark", crate::ui::appearance::Mode::Dark),
        ] {
            cx.update(|a| crate::ui::appearance::set_mode(look, a).unwrap());
            for (i, page) in workbench::Workbench::visual_settings_pages()
                .into_iter()
                .enumerate()
            {
                handle
                    .update(cx, |v, _, a| v.visual_settings_show(page, a))
                    .unwrap();
                wait(300).await;
                shot(&format!("tour-{scheme}-{i}"), cx);
            }
        }
        eprintln!("settings tour PASS");
        cx.update(|a| a.quit());
    }
}
