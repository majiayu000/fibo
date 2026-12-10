//! Which computer this page's plugins are on. In a window attached to another machine,
//! 安装 installs on that machine: its host fetches and sets it up there, as
//! `fibo plugins install <id>@<version>` in one of its terminals would, and what the window
//! shows from plugins (the status bar's quota, the context ring) is read there. 已安装,
//! uninstalling and switching still act on this computer's own plugins, and the page says so.
use super::*;
use fibo_core::protocol::{InstalledPlugin, PluginInstall, Reply, Request, rpc};

/// An install waiting for 确认安装: checked here, or by the attached machine's host, which
/// said what it will do there.
pub(in crate::workbench) enum Confirm {
    Here(market::Prepared),
    There { offer: Offer, lines: Vec<String> },
}
impl Confirm {
    pub(super) fn id(&self) -> &str {
        match self {
            Confirm::Here(p) => &p.id,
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
    let installed = match there {
        None => String::new(),
        Some(Ok(list)) if list.is_empty() => t!("{host} 上还没有装插件。", host),
        Some(Ok(list)) => {
            let names: Vec<String> = list
                .iter()
                .map(|p| match p.enabled {
                    true => format!("{} v{}", p.name, p.version),
                    false => t!(
                        "{name} v{version}（关着）",
                        name = p.name,
                        version = p.version
                    ),
                })
                .collect();
            let list = names.join(t!("、"));
            t!("{host} 上装了：{list}。", host, list)
        }
        Some(Err(e)) if too_old(e) => return Some(old_host(host)),
        Some(Err(e)) => t!("读不到 {host} 上装了哪些插件：{e}。", host, e),
    };
    Some(t!(
        "这个窗口连着 {host}：在这里安装的插件装到 {host} 上。{installed}「已安装」里列的、卸载和开关的仍是这台电脑的插件",
        host,
        installed
    ))
}

fn old_host(host: &str) -> String {
    t!(
        "{host} 上的 Fibo 太旧，不能从这里给它装插件：先更新 {host} 上的 Fibo，或在它的终端里运行 fibo plugins install <id>",
        host
    )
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
        Err(e) if too_old(&e) => Err(old_host(host)),
        Err(e) => Err(t!("没在 {host} 上装上「{name}」：{e}", host, name, e)),
    }
}

impl SettingsView {
    /// The machine this window shows, when it is not this one.
    pub(super) fn attached_name(&self) -> Option<String> {
        let host = self.host();
        host.attached().then(|| host.name())
    }
    fn there_socket(&self) -> Option<std::path::PathBuf> {
        self.host().attached().then_some(())?;
        Some(self.runtime.as_ref()?.join("workbench.sock"))
    }
    pub(super) fn machine_notice(&self) -> Option<gpui::Div> {
        scope_note(self.attached_name().as_deref(), self.market.there.as_ref()).map(|note| {
            div()
                .px(px(T::S16))
                .py(px(T::S10))
                .text_size(px(T::SMALL))
                .text_color(Tone::Warn.ink())
                .child(note)
        })
    }
    /// What the attached machine has installed, asked of its host in the background.
    pub(in crate::workbench) fn read_there(&mut self, cx: &mut Context<Self>) {
        let Some(socket) = self.there_socket() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let reply = cx
                .background_spawn(async move { rpc(&socket, &Request::Plugins) })
                .await;
            let result = match reply {
                Ok(Reply::Plugins(list)) => Ok(list),
                Ok(other) => Err(format!("{other:?}")),
                Err(e) => Err(e.to_string()),
            };
            let _ = this.update(cx, |this, cx| {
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
        let (Some(socket), Some(host)) = (self.there_socket(), self.attached_name()) else {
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
            let asked = socket.clone();
            let reply = cx
                .background_spawn(async move { rpc(&asked, &request) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.market.working = None;
                let result = match reply {
                    Ok(Reply::PluginInstall(PluginInstall::Ask(lines))) => {
                        this.market.confirm = Some(Confirm::There { offer, lines });
                        this.open_item(id, cx);
                        return;
                    }
                    Ok(Reply::PluginInstall(PluginInstall::Done)) => Ok(()),
                    Ok(other) => Err(format!("{other:?}")),
                    Err(e) => Err(e.to_string()),
                };
                this.market.done = Some(installed_there(&name, &version, &host, result));
                this.read_there(cx);
                // Its quota reading shows without waiting for the next periodic ask.
                crate::attach::Host::of(&socket).ask_quotas_again();
                cx.notify();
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
        }
    }

    #[test]
    fn an_attached_window_says_its_installs_go_to_that_machine() {
        assert_eq!(scope_note(None, None), None);
        let note = scope_note(Some("agentos"), Some(&Ok(vec![quota(true)]))).unwrap();
        assert!(note.contains("装到 agentos 上"), "{note}");
        assert!(note.contains("Claude 额度 v0.4.0"), "{note}");
        let ok = installed_there("Claude 额度", "0.4.0", "agentos", Ok(())).unwrap();
        assert!(ok.contains("装在 agentos 上"), "{ok}");
    }

    /// A host from before these requests refuses them; the page says to update it rather
    /// than showing the protocol's error.
    #[test]
    fn an_older_host_is_told_apart_in_words() {
        let refusal = "unsupported or invalid request: unknown variant `Plugins`".to_owned();
        let note = scope_note(Some("agentos"), Some(&Err(refusal.clone()))).unwrap();
        assert!(note.contains("先更新 agentos 上的 Fibo"), "{note}");
        let failed = installed_there("Claude 额度", "0.4.0", "agentos", Err(refusal)).unwrap_err();
        assert!(failed.contains("先更新 agentos 上的 Fibo"), "{failed}");
        assert!(!failed.contains("unknown variant"), "{failed}");
    }
}
