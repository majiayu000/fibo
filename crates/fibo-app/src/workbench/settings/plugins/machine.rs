//! Installed, Discover and details share one owner for this settings panel.
//! A missing host cannot turn an attached action into a local one.
use super::*;
use fibo_core::protocol::{InstalledPlugin, PluginInstall, Reply, Request};

/// An install waiting for 确认安装: checked here, or by the attached machine's host, which
/// said what it will do there.
pub(in crate::workbench) enum Confirm {
    Here(market::Prepared),
    There { offer: Offer, lines: Vec<String> },
}
impl Confirm {
    pub(super) fn id(&self) -> &str {
        match self {
            Confirm::Here(p) => &p.offer().entry.id,
            Confirm::There { offer, .. } => &offer.entry.id,
        }
    }
    /// What to say before 确认安装.
    pub(super) fn note(&self) -> String {
        match self {
            Confirm::Here(p) => {
                let lines = p.lines().join(t!("；"));
                if p.added.is_empty() {
                    t!("装上后它会：{lines}。确认吗？", lines)
                } else {
                    t!("{lines}。确认吗？", lines)
                }
            }
            Confirm::There { lines, .. } => {
                let lines = lines.join(t!("；"));
                t!("装上后它会：{lines}。确认吗？", lines)
            }
        }
    }
}

/// A host from before `Request::InstallPlugin` and `Request::Plugins` refuses them so.
fn too_old(error: &str) -> bool {
    error.contains("unsupported or invalid request")
}

/// What the page says in a window attached to `host`, with what its host listed; nothing for
/// this machine's own.
pub(super) fn scope_note(
    attached: Option<&str>,
    there: Option<&Result<Vec<InstalledPlugin>, String>>,
) -> Option<String> {
    let host = attached?;
    Some(match there {
        None => t!("正在读取 {host} 上的插件…", host),
        Some(Ok(list)) if list.is_empty() => t!("{host} 上还没有装插件。", host),
        Some(Ok(_)) => t!(
            "正在管理 {host} 上的插件。安装、开关和卸载都在这台电脑上生效。",
            host
        ),
        Some(Err(e)) if too_old(e) => old_host(host),
        Some(Err(e)) => t!("读不到 {host} 上装了哪些插件：{e}。", host, e),
    })
}

fn old_host(host: &str) -> String {
    t!(
        "{host} 上的 Fibo 不支持这项插件操作，请先更新 {host} 上的 Fibo",
        host
    )
}

impl Owner {
    pub(super) fn call(&self, request: &Request) -> Result<Reply, String> {
        use fibo_core::delivery::{self, Settled};
        match delivery::attempt_on(&self.socket, &self.instance, request) {
            Settled::Confirmed(reply) => Ok(reply),
            Settled::Refused(e) if too_old(&e) => Err(old_host(&self.name)),
            failure => Err(failure.words().unwrap_or_default()),
        }
    }
}

/// What a finished install on `host` says, or why it did not go.
pub(super) fn installed_there(
    name: &str,
    version: &str,
    host: &str,
    result: Result<(), String>,
) -> Result<String, String> {
    match result {
        Ok(()) => Ok(t!(
            "装好了「{name}」v{version}，装在 {host} 上，已经生效",
            name,
            version,
            host
        )),
        Err(e) => Err(t!("没在 {host} 上装上「{name}」：{e}", host, name, e)),
    }
}

impl SettingsView {
    pub(super) fn machine_notice(&self) -> Option<gpui::Div> {
        scope_note(
            self.plugin_owner.as_ref().map(|o| o.name.as_str()),
            self.market.there.as_ref(),
        )
        .map(|note| {
            div()
                .px(px(T::S16))
                .py(px(T::S10))
                .text_size(px(T::SMALL))
                .text_color(if matches!(self.market.there, Some(Err(_))) {
                    Tone::Warn.ink()
                } else {
                    T::color(T::secondary())
                })
                .child(note)
        })
    }
    /// What the attached machine has installed, asked of its host in the background.
    pub(in crate::workbench) fn read_there(&mut self, reload: bool, cx: &mut Context<Self>) {
        let Some(owner) = self.plugin_owner.clone() else {
            return;
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    if reload {
                        match owner.call(&Request::ReloadPlugins)? {
                            Reply::Ok => crate::attach::Host::of(&owner.socket).ask_quotas_again(),
                            other => return Err(format!("{other:?}")),
                        }
                    }
                    match owner.call(&Request::Plugins)? {
                        Reply::Plugins(list) => Ok(list),
                        other => Err(format!("{other:?}")),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.market.working = None;
                this.market.there = Some(result);
                cx.notify();
            });
        })
        .detach();
    }
    /// 安装 in an attached window: that machine's host fetches, checks and sets it up there;
    /// unconfirmed, it says what the plugin will do there when that must be asked. False
    /// in this machine's own window, which installs here.
    pub(super) fn install_there(
        &mut self,
        offer: Offer,
        confirmed: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(owner) = self.plugin_owner.clone() else {
            return false;
        };
        let (id, name, version) = (
            offer.entry.id.clone(),
            offer.entry.name.clone(),
            offer.entry.version.clone(),
        );
        self.market.confirm = None;
        self.market.working = Some(id.clone());
        self.market.done = None;
        cx.notify();
        let request = Request::InstallPlugin {
            id: id.clone(),
            version: version.clone(),
            confirmed,
        };
        cx.spawn(async move |this, cx| {
            let host = owner.name.clone();
            let reply = cx
                .background_spawn(async move { owner.call(&request) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let result = match reply {
                    Ok(Reply::PluginInstall(PluginInstall::Ask(lines))) => {
                        this.market.working = None;
                        this.market.confirm = Some(Confirm::There { offer, lines });
                        this.open_item(id, cx);
                        return;
                    }
                    Ok(Reply::PluginInstall(PluginInstall::Done)) => Ok(()),
                    Ok(other) => Err(format!("{other:?}")),
                    Err(e) => Err(e),
                };
                this.market.done = Some(installed_there(&name, &version, &host, result));
                this.plugins_changed(cx);
            });
        })
        .detach();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quota(enabled: bool) -> InstalledPlugin {
        InstalledPlugin {
            id: "claude-quota".into(),
            name: "Claude 额度".into(),
            version: "0.4.0".into(),
            enabled,
            provides: vec![Kind::Quota],
            description: None,
            touches: vec![],
            network: None,
        }
    }

    #[test]
    fn the_attached_inventory_owns_its_switch_and_cannot_pick_a_local_effect() {
        let list = [quota(false)];
        let items = catalog::items(&[], Some(&list));
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert!(item.installed());
        assert!(!item.builtin());
        assert!(!item.enabled());
        assert!(item.local().is_none());
        assert_eq!(item.id, list[0].id);
        assert!(item.pick.is_none());
        assert!(catalog::items(&[], Some(&[])).is_empty());
    }

    #[test]
    fn an_attached_window_says_its_installs_go_to_that_machine() {
        assert_eq!(scope_note(None, None), None);
        let note = scope_note(Some("agentos"), Some(&Ok(vec![quota(true)]))).unwrap();
        assert!(note.contains("管理 agentos 上的插件"), "{note}");
        assert!(note.contains("安装、开关和卸载"), "{note}");
        let ok = installed_there("Claude 额度", "0.4.0", "agentos", Ok(())).unwrap();
        assert!(ok.contains("装在 agentos 上"), "{ok}");
    }

    /// A host from before these requests refuses them; the page says to update it rather
    /// than showing the protocol's error.
    #[test]
    fn an_older_host_is_told_apart_in_words() {
        let refusal = "unsupported or invalid request: unknown variant `Plugins`".to_owned();
        let note = scope_note(Some("agentos"), Some(&Err(refusal))).unwrap();
        assert!(note.contains("先更新 agentos 上的 Fibo"), "{note}");
        assert!(!note.contains("unknown variant"), "{note}");
    }
}
