//! What the plugin page's buttons do: installing after asking, removing, switching. Each runs
//! off the UI thread, since a plugin's setup or teardown may take seconds.
use super::*;
use fibo_core::protocol::{PluginChange, Reply, Request};

impl SettingsView {
    /// Every way to install or update starts here: fetch it, read what it does, and ask
    /// when that runs commands (or an update adds to what runs). Nothing changes until then.
    pub(super) fn install_offer(&mut self, offer: Offer, cx: &mut Context<Self>) {
        // A window attached to another machine installs there.
        if self.install_there(offer.clone(), false, cx) {
            return;
        }
        let id = offer.entry.id.clone();
        self.market.confirm = None;
        self.market.working = Some(id);
        self.market.done = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let name = offer.entry.name.clone();
            let version = offer.entry.version.clone();
            let prepared = cx
                .background_spawn(async move {
                    let config = plugin::config().ok_or(t!("找不到配置目录").to_owned())?;
                    offer.prepare(&plugin::dir(config))
                })
                .await;
            let _ = this.update(cx, |this, cx| match prepared {
                Ok(p) if p.must_ask => {
                    this.market.working = None;
                    // The question is asked where its answer can be read in full.
                    let id = p.offer().entry.id.clone();
                    this.market.confirm = Some(machine::Confirm::Here(p));
                    this.open_item(id, cx);
                }
                Ok(p) => this.commit_install(p, name, version, cx),
                Err(e) => {
                    this.market.working = None;
                    this.market.done = Some(Err(t!("没装上「{name}」：{e}", name, e)));
                    cx.notify();
                }
            });
        })
        .detach();
    }
    /// Swaps a checked package in, off the UI thread: its setup may take seconds.
    pub(super) fn commit_install(
        &mut self,
        prepared: market::Prepared,
        name: String,
        version: String,
        cx: &mut Context<Self>,
    ) {
        self.market.confirm = None;
        self.market.working = Some(prepared.offer().entry.id.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { prepared.commit() }).await;
            let _ = this.update(cx, |this, cx| {
                this.market.working = None;
                this.market.done = Some(
                    result
                        .map(|_| t!("装好了「{name}」v{version}，已经生效", name, version))
                        .map_err(|e| t!("没装上「{name}」：{e}", name, e)),
                );
                this.plugins_changed(cx);
            });
        })
        .detach();
    }
    /// The question for a package waiting on this offer, if one is: what to say and the
    /// two buttons, for whichever row started it.
    pub(super) fn confirming(
        &self,
        offer: &Offer,
        cx: &Context<Self>,
    ) -> Option<(String, gpui::Div)> {
        let waiting = self.market.confirm.as_ref()?;
        if waiting.id() != offer.entry.id {
            return None;
        }
        let e = &offer.entry;
        let note = waiting.note();
        let (name, version) = (e.name.clone(), e.version.clone());
        let controls = div()
            .flex()
            .items_center()
            .gap(px(T::S8))
            .child(
                secondary(format!("plugin-cancel-{}", e.id), t!("取消")).on_click(cx.listener(
                    |this, _, _, cx| {
                        // Dropping it discards the staged copy.
                        this.market.confirm = None;
                        cx.notify();
                    },
                )),
            )
            .child(
                secondary(format!("plugin-confirm-{}", e.id), t!("确认安装")).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if this.market.working.is_none() {
                            match this.market.confirm.take() {
                                Some(machine::Confirm::Here(p)) => {
                                    this.commit_install(p, name.clone(), version.clone(), cx)
                                }
                                Some(machine::Confirm::There { offer, .. }) => {
                                    this.install_there(offer, true, cx);
                                }
                                None => {}
                            }
                        }
                    }),
                ),
            );
        Some((note, controls))
    }
    /// Off the UI thread: the plugin's `teardown` runs first and may take seconds.
    /// 卸载 runs the plugin's teardown, which may change other programs' settings: asked
    /// once before it goes, like an install is.
    pub(super) fn confirming_removal(
        &self,
        id: &str,
        name: &str,
        cx: &Context<Self>,
    ) -> Option<(String, gpui::Div)> {
        if self.market.removing.as_deref() != Some(id) {
            return None;
        }
        let (id, name) = (id.to_owned(), name.to_owned());
        let controls = div()
            .flex()
            .items_center()
            .gap(px(T::S8))
            .child(
                secondary(format!("plugin-remove-cancel-{id}"), t!("取消")).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.market.removing = None;
                        cx.notify();
                    },
                )),
            )
            .child(
                secondary(format!("plugin-remove-confirm-{id}"), t!("确认卸载")).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if this.market.working.is_none() {
                            this.market.removing = None;
                            this.uninstall(id.clone(), name.clone(), false, cx);
                        }
                    }),
                ),
            );
        Some((
            t!("卸载会删掉它的文件，并运行它的卸载步骤，撤销它装进别的程序的设置。确认吗？")
                .to_owned(),
            controls,
        ))
    }
    pub(super) fn uninstall(
        &mut self,
        id: String,
        name: String,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        self.change_plugin(id, name, PluginChange::Uninstall, force, cx);
    }

    pub(super) fn switch_plugin(
        &mut self,
        id: String,
        on: bool,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let name = match &self.plugin_owner {
            Some(_) => self
                .market
                .there
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .and_then(|list| list.iter().find(|p| p.id == id))
                .map(|p| &p.name),
            None => plugin::installed(&id).map(|p| &p.name),
        }
        .unwrap_or(&id)
        .clone();
        self.change_plugin(id, name, PluginChange::SetEnabled(on), force, cx);
    }

    /// Setup and teardown run off the UI thread, on the machine that supplied this row.
    fn change_plugin(
        &mut self,
        id: String,
        name: String,
        change: PluginChange,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let owner = self.plugin_owner.clone();
        self.market.working = Some(id.clone());
        self.market.stuck = None;
        self.market.done = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let which = id.clone();
            let reply = cx
                .background_spawn(async move {
                    match owner {
                        Some(owner) => owner.call(&Request::ChangePlugin {
                            id: which,
                            change,
                            force,
                        }),
                        None => Ok(Reply::PluginChanged(change.apply(&which, force))),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.plugin_owner.is_none() {
                    this.market.working = None;
                }
                let result = match reply {
                    Ok(Reply::PluginChanged(result)) => result,
                    failure => {
                        this.market.working = None;
                        this.market.done = Some(Err(match failure {
                            Err(e) => e,
                            Ok(other) => format!("{other:?}"),
                        }));
                        cx.notify();
                        return;
                    }
                };
                if result.is_err() && change != PluginChange::SetEnabled(true) {
                    this.market.stuck = Some((id, name.clone(), change == PluginChange::Uninstall));
                }
                match change {
                    PluginChange::Uninstall => {
                        this.market.done = Some(match result {
                            Ok(None) => Ok(t!("卸载了「{name}」", name)),
                            Ok(Some(w)) => Ok(t!("卸载了「{name}」。注意：{w}", name, w)),
                            Err(e) => Err(t!("没卸掉「{name}」：{e}", name, e)),
                        });
                    }
                    PluginChange::SetEnabled(on) => match result {
                        Ok(None) => {}
                        Ok(Some(w)) => this.market.done = Some(Ok(t!("停用了。注意：{w}", w))),
                        Err(e) if on => this.text_error = Some(t!("没能打开插件：{e}", e)),
                        Err(e) => {
                            this.market.done = Some(Err(t!("没能停用「{name}」：{e}", name, e)))
                        }
                    },
                }
                this.plugins_changed(cx);
            });
        })
        .detach();
    }
}
