//! Outer window's notices and deduplicated error strip while another machine's workbench
//! fills the main area (`hosts::hosted_frame`).
use super::*;

/// Equal text can share one notice, but only the issuing window owns its retry.
pub(super) fn outer_error_visible(
    outer: Option<&str>,
    embedded: Option<&str>,
    retry: bool,
) -> bool {
    outer.is_some_and(|error| retry || Some(error) != embedded)
}

impl Workbench {
    /// Same banner geometry and colors as `render/bars::notice_strip` for outer-window notices.
    fn hosted_notice_strip(
        &self,
        id: &'static str,
        text: &str,
        details: Vec<String>,
        reconnect: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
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
                d.tooltip(super::super::diagnostics::tip(details))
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
                    button("outer-reconnect-host", text)
                        .flex_shrink_0()
                        .text_color(ink)
                        .on_click(cx.listener(|this, _, _, cx| this.reconnect(cx))),
                )
            })
            .into_any_element()
    }

    pub(in crate::workbench) fn hosted_strips(
        &self,
        view: &Entity<Workbench>,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let mut strips = Vec::new();
        let status = cx
            .try_global::<crate::desktop::Status>()
            .map(|s| s.0.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if self.store.cut_off() {
            let mut details: Vec<String> = self
                .store
                .cut_off_reason()
                .map(str::to_owned)
                .into_iter()
                .collect();
            details.extend(status);
            let (text, _) = Self::cut_off_words(self.gave_up_reconnecting());
            strips.push(self.hosted_notice_strip(
                "outer-connection-notice",
                text,
                details,
                true,
                cx,
            ));
        } else if let Some(status) = status.filter(|_| !self.store.link_down()) {
            let (text, detail) = status.split_once('：').unwrap_or((&status, ""));
            strips.push(self.hosted_notice_strip(
                "outer-connection-notice",
                text,
                vec![detail.to_string()],
                false,
                cx,
            ));
        }
        if !self.store.link_down() && self.store.recognition().host_state_interrupted {
            strips.push(self.hosted_notice_strip(
                "outer-interrupted-host-notice",
                t!("后台处理意外中断"),
                vec![t!("后台仍在运行。请核对刚才的操作是否完成。").to_owned()],
                false,
                cx,
            ));
        }
        if let Some(details) = self.store.worker_warnings() {
            strips.push(self.hosted_notice_strip(
                "outer-host-worker-notice",
                t!("部分后台任务异常"),
                details,
                false,
                cx,
            ));
        }
        if !self.store.link_down()
            && let Some(error) = &self.store.recognition().workspace_write_error
        {
            strips.push(self.hosted_notice_strip(
                "outer-workspace-write-notice",
                t!("工作区保存失败"),
                vec![error.clone()],
                false,
                cx,
            ));
        }
        let embedded_error = view.read(cx).shown_error();
        if outer_error_visible(
            self.shown_error(),
            embedded_error,
            self.shown_retry().is_some(),
        ) && let Some(strip) = self.error_strip(cx)
        {
            strips.push(strip.into_any_element());
        }
        strips
    }
}

#[cfg(test)]
mod tests {
    use super::outer_error_visible;

    #[test]
    fn equal_messages_must_not_hide_the_owners_retry() {
        assert!(outer_error_visible(Some("lost"), Some("lost"), true));
        assert!(!outer_error_visible(None, Some("lost"), true));
    }

    #[test]
    fn outer_error_shows_unless_embedded_view_shows_the_same_error() {
        assert!(!outer_error_visible(None, None, false));
        assert!(!outer_error_visible(None, Some("remote err"), false));
        assert!(outer_error_visible(Some("outer err"), None, false));
        assert!(outer_error_visible(
            Some("outer err"),
            Some("remote err"),
            false
        ));
        assert!(!outer_error_visible(
            Some("same err"),
            Some("same err"),
            false
        ));
    }
}
