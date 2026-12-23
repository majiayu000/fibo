//! 「保持唤醒」 on the bar, only while the host whose workbench this is keeps its computer
//! awake (`fibo_core::awake`): what for, until when, and the way to the switch.
use super::*;

impl Workbench {
    pub(super) fn awake_item(&self, roomy: bool, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let kept = self
            .store
            .recognition()
            .keep_awake
            .as_ref()?
            .held
            .as_ref()?;
        // Cut off, whether it still holds is not known.
        if self.store.cut_off() {
            return None;
        }
        let title = if self.host.attached() {
            t!("{name} 正在保持唤醒", name = self.host.name())
        } else {
            t!("这台电脑正在保持唤醒").into()
        };
        let why = kept.why();
        Some(
            item("status-awake", false)
                .aria_label(format!("{title}{}{why}", t!("：")))
                .child(if roomy {
                    t!("保持唤醒 · {why}", why)
                } else {
                    t!("保持唤醒").into()
                })
                .tooltip(crate::workbench::diagnostics::tip(vec![
                    title,
                    why,
                    t!(
                        "最晚到 {when}；屏幕照常熄灭，合上盖子仍会睡眠",
                        when = fibo_core::time::upcoming(kept.until, now())
                    ),
                    t!("点开设置，可以关掉").into(),
                ]))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.show_settings_page(settings::Page::General, window, cx)
                }))
                .into_any_element(),
        )
    }
}
