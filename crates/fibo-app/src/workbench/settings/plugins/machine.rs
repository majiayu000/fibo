//! Which computer this page's plugins are on. They are always this one's
//! (`~/.config/fibo/plugins`): a window attached to another machine still installs,
//! removes and switches here, while what it shows from plugins (the status bar's quota,
//! the context ring) is read on that machine. The page says so, so a reading missing
//! there is not "fixed" by an install here.
use super::*;

/// What the page says in a window attached to `attached`; nothing for this machine's own.
pub(super) fn scope_note(attached: Option<&str>) -> Option<String> {
    attached.map(|host| {
        t!(
            "这里装、卸、开关的是这台电脑上的插件，不会装到 {host}。这个窗口的额度和上下文读数来自 {host} 自己装的插件：要在 {host} 上用，在它的终端里运行 fibo plugins install <id>",
            host
        )
    })
}

/// What a finished install says: in an attached window, where it went.
pub(super) fn installed(name: &str, version: &str, attached: Option<&str>) -> String {
    match attached {
        None => t!("装好了「{name}」v{version}，已经生效", name, version),
        Some(host) => t!(
            "装好了「{name}」v{version}，装在这台电脑上；{host} 上没有装",
            name,
            version,
            host
        ),
    }
}

impl SettingsView {
    /// The machine this window shows, when it is not this one.
    pub(super) fn attached_name(&self) -> Option<String> {
        let host = self.host();
        host.attached().then(|| host.name())
    }
    pub(super) fn machine_notice(&self) -> Option<gpui::Div> {
        scope_note(self.attached_name().as_deref()).map(|note| {
            div()
                .px(px(T::S16))
                .py(px(T::S10))
                .text_size(px(T::SMALL))
                .text_color(Tone::Warn.ink())
                .child(note)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_attached_window_says_its_plugins_are_this_computers() {
        assert_eq!(scope_note(None), None);
        let note = scope_note(Some("agentos")).unwrap();
        assert!(note.contains("agentos"), "{note}");
        assert!(note.contains("fibo plugins install"), "{note}");
        assert!(installed("Claude 额度", "0.4.0", Some("agentos")).contains("agentos"));
        assert!(!installed("Claude 额度", "0.4.0", None).contains("agentos"));
    }
}
