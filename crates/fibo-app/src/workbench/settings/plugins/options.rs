//! Per-plugin settings (`options` in `plugin.json`) and right-click action switches.
use super::*;
use fibo_core::plugin;

/// The next choice value to cycle to when clicking a `Choice` option, or `None` when the
/// option declares no choices (so empty manifests never divide by zero or index out of bounds).
pub(super) fn next_choice<'a>(choices: &'a [String], current: &str) -> Option<&'a str> {
    if choices.is_empty() {
        return None;
    }
    let idx = choices
        .iter()
        .position(|c| c == current)
        .map_or(0, |i| (i + 1) % choices.len());
    choices.get(idx).map(String::as_str)
}

impl SettingsView {
    /// One plugin setting under its plugin.
    pub(super) fn option_row(
        &self,
        id: &str,
        o: fibo_core::plugin_context::Opt,
        v: serde_json::Value,
        cx: &Context<Self>,
    ) -> gpui::Div {
        use fibo_core::plugin_context::{Opt, OptKind};
        let said = o.description.as_deref().unwrap_or_default();
        let note = match (o.secret, fibo_core::secret::SUPPORTED) {
            (false, _) => said.to_owned(),
            (true, true) => t!("{said}（存在钥匙串里，不写进文件）", said),
            (true, false) => t!("{said}（这台电脑上还不能保存密钥）", said),
        };
        let title = t!("　└ {title}", title = o.title);
        let (pid, key) = (id.to_owned(), o.key.clone());
        let save = move |this: &mut Self, value: serde_json::Value, cx: &mut Context<Self>| {
            this.text_error = plugin::config()
                .map(plugin::dir)
                .ok_or_else(|| t!("找不到配置目录").to_owned())
                .and_then(|d| fibo_core::plugin_context::set(&d, &pid, &key, value))
                .err();
            cx.notify();
        };
        let key_id = format!("plugin-option-{id}-{}", o.key);
        let editing = self
            .market
            .editing
            .as_ref()
            .filter(|(i, k, ..)| i == id && *k == o.key)
            .map(|(_, _, f, _)| f.clone());
        let control = match o.kind {
            OptKind::Boolean => {
                let on = v.as_bool().unwrap_or(false);
                div().child(self.switch(key_id, on, cx).on_click(
                    cx.listener(move |this, _, _, cx| save(this, serde_json::Value::Bool(!on), cx)),
                ))
            }
            OptKind::Choice => {
                let now = v.as_str().unwrap_or_default().to_owned();
                match next_choice(&o.choices, &now) {
                    Some(next) => {
                        let next = serde_json::Value::String(next.to_owned());
                        div().child(secondary(key_id, format!("{now} ▸")).on_click(
                            cx.listener(move |this, _, _, cx| save(this, next.clone(), cx)),
                        ))
                    }
                    None => div()
                        .text_size(px(T::SMALL))
                        .text_color(T::color(T::secondary()))
                        .child(if now.is_empty() {
                            t!("（空）").to_owned()
                        } else {
                            now
                        }),
                }
            }
            OptKind::String | OptKind::Number => match editing {
                Some(field) => div().w(px(T::OPTION_FIELD)).child(field),
                None => {
                    let shown = Opt::text(&v);
                    let (pid, opt) = (id.to_owned(), o.clone());
                    div()
                        .flex()
                        .items_center()
                        .gap(px(T::S8))
                        .child(
                            div()
                                .text_size(px(T::SMALL))
                                .text_color(T::color(T::secondary()))
                                .child(if shown.is_empty() {
                                    t!("（空）").to_owned()
                                } else if o.secret {
                                    fibo_core::i18n::say(&shown).to_owned()
                                } else {
                                    shown.clone()
                                }),
                        )
                        .child(secondary(key_id, t!("改")).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.edit_option(&pid, &opt, &shown, window, cx)
                            },
                        )))
                }
            },
        };
        self.row(false, &title, &note, control)
    }

    /// Opens a field for a text or number setting; Enter saves it, Esc leaves it.
    fn edit_option(
        &mut self,
        id: &str,
        opt: &fibo_core::plugin_context::Opt,
        current: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A secret is never shown back: you can only type a new one.
        let (start, masked) = if opt.secret {
            ("", true)
        } else {
            (current, false)
        };
        let field = cx.new(|cx| {
            let field = crate::ui::field::Field::new(&opt.title, start, cx).compact();
            if masked { field.masked() } else { field }
        });
        window.focus(&field.focus_handle(cx), cx);
        let key = opt.key.clone();
        let opt = opt.clone();
        let pid = id.to_owned();
        let events = cx.subscribe(&field, move |this, field, event, cx| {
            if let crate::ui::field::FieldEvent::Submit = event {
                let text = field.read(cx).text.clone();
                this.text_error = opt
                    .parse(&text)
                    .and_then(|v| {
                        plugin::config()
                            .map(plugin::dir)
                            .ok_or_else(|| t!("找不到配置目录").to_owned())
                            .and_then(|d| fibo_core::plugin_context::set(&d, &pid, &opt.key, v))
                    })
                    .err();
            }
            this.market.editing = None;
            cx.notify();
        });
        self.market.editing = Some((id.to_owned(), key, field, events));
        cx.notify();
    }

    /// One plugin's right-click actions, each with its own switch.
    pub(super) fn action_rows(
        &self,
        p: &fibo_core::plugin::Plugin,
        cx: &Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        fibo_core::action::all()
            .iter()
            .filter(|a| a.file.parent() == Some(p.dir.as_path()))
            .map(|a| {
                let on = a.enabled();
                let aid = a.id.clone();
                self.row(
                    false,
                    &t!("　└ {title}", title = a.title),
                    &a.command,
                    self.switch(format!("action-switch-{}", a.id), on, cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.text_error = fibo_core::action::set_enabled(&aid, !on).err();
                            cx.notify();
                        })),
                )
                .into_any_element()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::next_choice;

    #[test]
    fn empty_choice_list_returns_none_without_panicking() {
        assert_eq!(next_choice(&[], ""), None);
        assert_eq!(next_choice(&[], "a"), None);
    }

    #[test]
    fn choice_cycles_and_recovers_from_unknown_current_value() {
        let choices = vec!["a".to_owned(), "b".to_owned(), "c".to_owned()];
        assert_eq!(next_choice(&choices, "a"), Some("b"));
        assert_eq!(next_choice(&choices, "c"), Some("a"));
        assert_eq!(next_choice(&choices, "unknown"), Some("a"));
        assert_eq!(next_choice(&["only".to_owned()], "only"), Some("only"));
    }
}
