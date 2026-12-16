//! Installed, Discover and details share one owner for this settings panel.
//! A missing host cannot turn an attached action into a local one.
use super::*;
use fibo_core::protocol::{InstalledPlugin, PluginInstall, Reply, Request};

/// An install waiting for 确认安装: checked here, or by the attached machine's host, which
/// said what it will do there.
pub(in crate::workbench) enum Confirm {
    Here(market::Prepared),
    There {
        offer: Offer,
        replacing: Option<PluginTarget>,
        lines: Vec<String>,
        confirmation: String,
    },
}
impl Confirm {
    pub(super) fn offer(&self) -> &Offer {
        match self {
            Confirm::Here(p) => p.offer(),
            Confirm::There { offer, .. } => offer,
        }
    }
    pub(super) fn confirmation(&self) -> &str {
        match self {
            Confirm::Here(p) => p.confirmation(),
            Confirm::There { confirmation, .. } => confirmation,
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
    receipt: Option<&Result<String, String>>,
) -> Option<String> {
    let host = attached?;
    let status = match there {
        None => t!("正在读取 {host} 上的插件…", host),
        Some(Ok(list)) if list.is_empty() => t!("{host} 上还没有装插件。", host),
        Some(Ok(_)) => t!(
            "正在管理 {host} 上的插件。安装、开关和卸载都在这台电脑上生效。",
            host
        ),
        Some(Err(e)) if too_old(e) => old_host(host),
        Some(Err(e)) => t!("读不到 {host} 上装了哪些插件：{e}。", host, e),
    };
    // The page returns before drawing the operation receipt when the list is unavailable.
    if !matches!(there, Some(Ok(_)))
        && let Some(Ok(note) | Err(note)) = receipt
    {
        return Some(format!("{note}\n{status}"));
    }
    Some(status)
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

/// A completed file swap says nothing about whether a plugin is running.
pub(super) fn installed(
    name: &str,
    version: &str,
    host: Option<&str>,
    enabled: bool,
    reload_error: Option<String>,
) -> Result<String, String> {
    let location = match host {
        Some(host) => t!(
            "装好了「{name}」v{version}，装在 {host} 上",
            name,
            version,
            host
        ),
        None => t!("装好了「{name}」v{version}", name, version),
    };
    let state = if enabled {
        t!("插件已启用")
    } else {
        t!("插件仍处于停用状态")
    };
    let note = t!("{location}，{state}", location, state);
    match reload_error {
        Some(warning) => Err(t!("{note}。{warning}", note, warning)),
        None if host.is_some() => Ok(t!("{note}。后台已重新读取插件", note)),
        None => Ok(note),
    }
}

impl Market {
    /// A catalog fetch may finish while the question is visible or still being prepared.
    pub(super) fn check_confirmation(&mut self) {
        if let Some(waiting) = &self.confirm {
            let offer = waiting.offer();
            if !self
                .offers()
                .iter()
                .any(|o| o.entry.id == offer.entry.id && o.fingerprint() == offer.fingerprint())
            {
                self.confirm = None;
                self.done = Some(Err(t!(
                    "插件包、来源或权限与所选版本不一致，请重新读取目录再安装"
                )
                .into()));
            }
        }
    }
    /// A delayed click must not consume a newer question, including one for the same id.
    pub(super) fn take_confirmation(&mut self, shown: &str) -> Option<Confirm> {
        if self.working.is_some()
            || self
                .confirm
                .as_ref()
                .is_none_or(|c| c.confirmation() != shown)
        {
            self.done = Some(Err(t!(
                "插件版本、开关或确认内容已变化，请重新检查后再安装"
            )
            .into()));
            return None;
        }
        self.check_confirmation();
        self.confirm.take()
    }
}

impl SettingsView {
    pub(super) fn ask_install(&mut self, pending: Confirm, cx: &mut Context<Self>) {
        self.market.working = None;
        self.market.confirm = Some(pending);
        self.market.check_confirmation();
        if let Some(waiting) = &self.market.confirm {
            self.open_item(waiting.offer().entry.id.clone(), cx);
        } else {
            cx.notify();
        }
    }
    pub(super) fn machine_notice(&self) -> Option<gpui::Div> {
        scope_note(
            self.plugin_owner.as_ref().map(|o| o.name.as_str()),
            self.market.there.as_ref(),
            self.market.done.as_ref(),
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
        replacing: Option<PluginTarget>,
        confirmation: Option<String>,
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
            package: offer.fingerprint(),
            replacing: replacing.clone(),
            confirmation,
        };
        cx.spawn(async move |this, cx| {
            let host = owner.name.clone();
            let reply = cx
                .background_spawn(async move { owner.call(&request) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let result = match reply {
                    Ok(Reply::PluginInstall(PluginInstall::Ask {
                        lines,
                        confirmation,
                    })) => {
                        this.ask_install(
                            Confirm::There {
                                offer,
                                replacing,
                                lines,
                                confirmation,
                            },
                            cx,
                        );
                        return;
                    }
                    Ok(Reply::PluginInstall(PluginInstall::Done {
                        enabled,
                        reload_error,
                    })) => installed(&name, &version, Some(&host), enabled, reload_error),
                    Ok(other) => Err(format!("{other:?}")),
                    Err(e) => Err(t!("在 {host} 上安装「{name}」：{e}", host, name, e)),
                };
                this.market.done = Some(result);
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
            revision: Some("shown".into()),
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
        assert_eq!(scope_note(None, None, None), None);
        let note = scope_note(Some("agentos"), Some(&Ok(vec![quota(true)])), None).unwrap();
        assert!(note.contains("管理 agentos 上的插件"), "{note}");
        assert!(note.contains("安装、开关和卸载"), "{note}");
        let ok = installed("Claude 额度", "0.4.0", Some("agentos"), true, None).unwrap();
        assert!(ok.contains("装在 agentos 上"), "{ok}");
    }

    /// A host from before these requests refuses them; the page says to update it rather
    /// than showing the protocol's error.
    #[test]
    fn an_older_host_is_told_apart_in_words() {
        let refusal = "unsupported or invalid request: unknown variant `Plugins`".to_owned();
        let note = scope_note(Some("agentos"), Some(&Err(refusal)), None).unwrap();
        assert!(note.contains("先更新 agentos 上的 Fibo"), "{note}");
        assert!(!note.contains("unknown variant"), "{note}");
    }

    #[test]
    fn installed_does_not_claim_it_is_already_running() {
        for host in [None, Some("agentos")] {
            let receipt = installed("Test", "1", host, false, None).unwrap();
            assert!(
                receipt.contains("停用") && !receipt.contains("生效"),
                "{receipt}"
            );
            assert_eq!(receipt.contains("后台已重新读取"), host.is_some());
        }
        let partial = installed(
            "Test",
            "2",
            Some("agentos"),
            true,
            Some("reload failed".into()),
        )
        .unwrap_err();
        assert!(
            partial.contains("装好了")
                && partial.contains("启用")
                && partial.contains("reload failed"),
            "{partial}"
        );
    }

    #[test]
    fn only_the_reviewed_offer_can_consume_its_own_question() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("fibo-pending-offer-{}", std::process::id()));
        let catalog = root.join("catalog");
        let plugin = catalog.join("sample");
        fs::create_dir_all(&plugin).unwrap();
        fs::write(
            plugin.join("plugin.json"),
            r#"{"api":1,"id":"sample","name":"Sample","version":"1.0.0","provides":["hooks"]}"#,
        )
        .unwrap();
        fs::write(
            plugin.join("hooks.json"),
            r#"{"api":1,"hooks":[{"id":"ok","on":["done"],"command":"true"}]}"#,
        )
        .unwrap();
        let offer = Offer {
            entry: market::index_of(&catalog).unwrap().plugins.remove(0),
            source: market::Source::Bundled(catalog),
            publisher: market::Publisher::Official,
        };
        let pending = offer.prepare(&root.join("plugins")).unwrap();
        let mut page = Market {
            bundled: vec![offer.clone()],
            confirm: Some(Confirm::Here(pending)),
            ..Default::default()
        };
        let mut newer = offer.clone();
        newer.entry.version = "2.0.0".into();
        page.remote = Some(Ok(vec![newer]));
        page.check_confirmation();
        assert!(page.confirm.is_none() && page.done.as_ref().unwrap().is_err());

        page.remote = None;
        let waiting = || Confirm::There {
            offer: offer.clone(),
            replacing: None,
            lines: vec!["a new command".into()],
            confirmation: "current".into(),
        };
        page.confirm = Some(waiting());
        assert!(page.take_confirmation("earlier").is_none());
        assert!(page.take_confirmation("current").is_some());
        page.confirm = Some(waiting());
        page.bundled[0].entry.network = Some(true);
        assert!(page.take_confirmation("current").is_none());
        assert!(page.confirm.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_failed_inventory_refresh_keeps_the_install_receipt() {
        let page = Market {
            done: Some(installed(
                "Sample",
                "2",
                Some("fixture"),
                false,
                Some("reload failed".into()),
            )),
            there: Some(Err("inventory failed".into())),
            ..Default::default()
        };
        let note = scope_note(Some("fixture"), page.there.as_ref(), page.done.as_ref()).unwrap();
        for fact in ["Sample", "停用", "reload failed", "inventory failed"] {
            assert!(note.contains(fact), "{note}");
        }
    }
}
