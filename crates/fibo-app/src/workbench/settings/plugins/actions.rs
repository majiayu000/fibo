//! What the plugin page's buttons do: installing after asking, removing, switching. Each runs
//! off the UI thread, since a plugin's setup or teardown may take seconds.
use super::*;
use fibo_core::protocol::{Reply, Request};

/// Keep the owner notification alive independently of the panel's receipt.
fn finish_change(
    view: &gpui::WeakEntity<SettingsView>,
    cx: &mut gpui::AsyncApp,
    after_close: Option<ReloadAfterClose>,
    display: impl FnOnce(&mut SettingsView, &mut Context<SettingsView>),
) {
    if view.update(cx, display).is_err()
        && let Some(reload) = after_close
    {
        reload(cx);
    }
}

impl SettingsView {
    /// Every way to install or update starts here: fetch it, read what it does, and ask
    /// when that runs commands (or an update adds to what runs). Nothing changes until then.
    pub(super) fn install_offer(
        &mut self,
        offer: Offer,
        replacing: Option<PluginTarget>,
        cx: &mut Context<Self>,
    ) {
        // A window attached to another machine installs there.
        if self.install_there(offer.clone(), replacing.clone(), None, cx) {
            return;
        }
        let id = offer.entry.id.clone();
        self.market.confirm = None;
        self.market.working = Some(id);
        self.market.done = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let name = offer.entry.name.clone();
            let prepared = cx
                .background_spawn(async move {
                    let config = plugin::config().ok_or(t!("找不到配置目录").to_owned())?;
                    offer.prepare_for(&plugin::dir(config), replacing.as_ref())
                })
                .await;
            let _ = this.update(cx, |this, cx| match prepared {
                Ok(p) if p.must_ask => this.ask_install(machine::Confirm::Here(p), cx),
                Ok(p) => this.commit_install(p, cx),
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
    fn commit_install(&mut self, prepared: market::Prepared, cx: &mut Context<Self>) {
        self.market.confirm = None;
        let e = &prepared.offer().entry;
        let (name, version, enabled) = (e.name.clone(), e.version.clone(), prepared.enabled());
        self.market.working = Some(e.id.clone());
        let after_close = self.reload_after_close.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { prepared.commit() }).await;
            finish_change(&this, cx, after_close, |this, cx| {
                this.market.working = None;
                this.market.done = Some(
                    result
                        .map_err(|e| t!("安装「{name}」：{e}", name, e))
                        .and_then(|_| machine::installed(&name, &version, None, enabled, None)),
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
        let e = &waiting.offer().entry;
        if e.id != offer.entry.id {
            return None;
        }
        let note = waiting.note();
        let shown = waiting.confirmation().to_owned();
        let cancel = shown.clone();
        let controls = div()
            .flex()
            .items_center()
            .gap(px(T::S8))
            .child(
                secondary(format!("plugin-cancel-{}", e.id), t!("取消")).on_click(cx.listener(
                    move |this, _, _, cx| {
                        // Dropping it discards only the staged copy this button belongs to.
                        this.market.take_confirmation(&cancel);
                        cx.notify();
                    },
                )),
            )
            .child(
                secondary(format!("plugin-confirm-{}", e.id), t!("确认安装")).on_click(
                    cx.listener(move |this, _, _, cx| {
                        match this.market.take_confirmation(&shown) {
                            Some(machine::Confirm::Here(p)) => this.commit_install(p, cx),
                            Some(machine::Confirm::There {
                                offer,
                                replacing,
                                confirmation,
                                ..
                            }) => {
                                this.install_there(offer, replacing, Some(confirmation), cx);
                            }
                            None => cx.notify(),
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
        target: &PluginTarget,
        name: &str,
        cx: &Context<Self>,
    ) -> Option<(String, gpui::Div)> {
        if self.market.removing.as_ref() != Some(target) {
            return None;
        }
        let (id, name) = (target.id.clone(), name.to_owned());
        let target = target.clone();
        let cancel = target.clone();
        let controls = div()
            .flex()
            .items_center()
            .gap(px(T::S8))
            .child(
                secondary(format!("plugin-remove-cancel-{id}"), t!("取消")).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if this.market.removing.as_ref() != Some(&cancel) {
                            return;
                        }
                        this.market.removing = None;
                        cx.notify();
                    },
                )),
            )
            .child(
                secondary(format!("plugin-remove-confirm-{id}"), t!("确认卸载")).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if this.market.working.is_none() {
                            if this.market.removing.as_ref() != Some(&target) {
                                this.market.done = Some(Err(t!(
                                    "插件已更换、移除或开关已变化，请重新读取后再操作"
                                )
                                .into()));
                                cx.notify();
                                return;
                            }
                            this.market.removing = None;
                            this.change_plugin(
                                target.clone(),
                                name.clone(),
                                PluginChange::Uninstall,
                                false,
                                cx,
                            );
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
    /// Setup and teardown run off the UI thread, on the machine that supplied this row.
    pub(super) fn change_plugin(
        &mut self,
        target: PluginTarget,
        name: String,
        change: PluginChange,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if force
            && self
                .market
                .stuck
                .as_ref()
                .is_none_or(|(shown, _, action)| shown != &target || *action != change)
        {
            self.market.done = Some(Err(
                t!("插件已更换、移除或开关已变化，请重新读取后再操作").into()
            ));
            cx.notify();
            return;
        }
        let owner = self.plugin_owner.clone();
        let after_close = self.reload_after_close.clone().filter(|_| owner.is_none());
        self.market.working = Some(target.id.clone());
        self.market.stuck = None;
        self.market.done = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let which = target.clone();
            let reply = cx
                .background_spawn(async move {
                    match owner {
                        Some(owner) => owner.call(&Request::ChangePlugin {
                            target: which,
                            change,
                            force,
                        }),
                        None => change.apply(&which, force).map(Reply::PluginChanged),
                    }
                })
                .await;
            let after_close = after_close.filter(|_| matches!(reply, Ok(Reply::PluginChanged(_))));
            finish_change(&this, cx, after_close, |this, cx| {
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
                    this.market.stuck = Some((target, name.clone(), change));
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
                        Ok(Some(w)) if on => {
                            this.market.done = Some(Ok(t!("已启用。注意：{w}", w)))
                        }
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

#[cfg(all(test, feature = "visual-test"))]
#[gpui::test]
fn closing_the_panel_during_install_keeps_the_reload(cx: &mut gpui::TestAppContext) {
    use std::{cell::Cell, fs, rc::Rc};
    let root = std::env::temp_dir().join(format!("fibo-late-install-{}", std::process::id()));
    let catalog = root.join("catalog");
    let plugin = catalog.join("test");
    fs::create_dir_all(&plugin).unwrap();
    fs::write(
        plugin.join("plugin.json"),
        r#"{"api":1,"id":"test","name":"Test","provides":["effects"]}"#,
    )
    .unwrap();
    fs::write(
        plugin.join("effects.json"),
        r#"{"api":1,"complete":{"style":"sweep"}}"#,
    )
    .unwrap();
    let offer = Offer {
        entry: market::index_of(&catalog).unwrap().plugins.remove(0),
        source: market::Source::Bundled(catalog),
        publisher: market::Publisher::Official,
    };
    let plugins = root.join("plugins");
    let pending = offer.prepare(&plugins).unwrap();
    let notices = Rc::new(Cell::new(0));
    let settings =
        cx.new(|cx| SettingsView::new(Settings::default(), false, None, Default::default(), cx));
    let seen = notices.clone();
    cx.update(|cx| {
        cx.subscribe(&settings, move |_, action: &SettingsAction, _| {
            if matches!(action, SettingsAction::PluginsChanged) {
                seen.set(seen.get() + 1);
            }
        })
        .detach();
    });
    let after_close = notices.clone();
    settings.update(cx, |view, cx| {
        view.reload_after_close = Some(Rc::new(move |_| after_close.set(after_close.get() + 1)));
        view.commit_install(pending, cx);
    });
    let weak = settings.downgrade();
    drop(settings);
    cx.run_until_parked();
    assert!(weak.upgrade().is_none());
    assert!(plugins.join("test/plugin.json").is_file());
    fs::remove_dir_all(root).unwrap();
    assert_eq!(notices.get(), 1);
}
