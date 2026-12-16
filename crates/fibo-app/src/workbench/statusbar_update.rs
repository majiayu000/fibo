//! A click installs the offer, opens its release page on Linux, or retries a pending
//! restart. For Homebrew and failed installs, 设置 › 关于 explains what to do.
use super::statusbar::item;
use super::*;
use crate::update::{self, Phase};

impl Workbench {
    pub(super) fn update_item(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let u = update::updates(cx)?;
        let release = u.offered()?;
        let version = &release.version;
        let (text, tone, tip) = match &u.phase {
            Phase::Available(_) => (
                t!("新版本 {version} · 更新", version),
                Tone::Ok,
                if fibo_core::update::KEEPS_TERMINALS {
                    t!(
                        "当前 {current}；更新后 App 自动重启，终端继续运行",
                        current = u.current
                    )
                } else {
                    t!(
                        "当前 {current}；更新后 App 自动重启，正在运行的终端会关闭",
                        current = u.current
                    )
                },
            ),
            Phase::Installing(_) => (
                t!("正在更新到 {version}…", version),
                Tone::Ok,
                if fibo_core::update::INSTALLER {
                    t!("下载、校验后运行安装程序，然后自动重启")
                } else {
                    t!("下载、校验签名后替换 App，然后自动重启")
                }
                .into(),
            ),
            Phase::Homebrew(_) => (
                t!("新版本 {version}", version),
                Tone::Ok,
                t!(
                    "这份由 Homebrew 安装：运行 {v1}",
                    v1 = fibo_core::update::BREW_COMMAND
                ),
            ),
            Phase::Page(_) => (
                t!("新版本 {version}", version),
                Tone::Ok,
                t!(
                    "当前 {current}；点击打开发布页，下载新的安装包",
                    current = u.current
                ),
            ),
            Phase::RestartPending { message, .. } => (
                t!("{version} 已安装 · 重启", version),
                Tone::Warn,
                message.clone(),
            ),
            Phase::Failed { message, .. } => {
                (t!("{version} 没装上", version), Tone::Warn, message.clone())
            }
            _ => return None,
        };
        let direct_action = matches!(
            u.phase,
            Phase::Available(_) | Phase::Page(_) | Phase::RestartPending { .. }
        );
        let busy = matches!(u.phase, Phase::Installing(_));
        Some(
            item("status-update", false)
                .aria_label(text.clone())
                .gap(px(T::S4))
                .child(div().size(px(T::DOT)).rounded_full().bg(tone.dot()))
                .child(div().text_color(tone.ink()).child(text))
                .tooltip(super::diagnostics::tip(vec![tip]))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if direct_action {
                        update::install(cx);
                    } else if !busy {
                        this.show_settings_page(settings::Page::About, window, cx);
                    }
                }))
                .into_any_element(),
        )
    }
}

pub(super) fn divider() -> gpui::Div {
    div()
        .w(px(T::BORDER_WIDTH))
        .h(px(T::S14))
        .mx(px(T::S4))
        .bg(T::color(T::border()))
}
