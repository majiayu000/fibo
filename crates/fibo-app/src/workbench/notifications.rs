//! An embedded workspace already has a subscription. Observe its accepted snapshots
//! once per host, independent of the selected space, sidebar layout and foreground tab.
use super::*;
use crate::{desktop, machines::Link};
use std::sync::Arc;

impl Workbench {
    fn notice_owner(&self, instance: &str, cx: &gpui::App) -> Option<(String, Entity<Self>)> {
        self.hosts
            .views
            .iter()
            .find(|(host, view)| {
                let w = view.read(cx);
                w.store.workspace_instance() == Some(instance)
                    && hosts::embedded_link(&w.store) == Link::Online
                    && self
                        .machine_index(host)
                        .is_some_and(|i| self.listed_machine(i))
            })
            .cloned()
    }

    /// Resolve only against a current, attended computer. An OS payload is never a path.
    pub(crate) fn notice_socket(&self, instance: &str, cx: &gpui::App) -> Option<PathBuf> {
        let (_, view) = self.notice_owner(instance, cx)?;
        Some(view.read(cx).store.socket().to_owned())
    }

    pub(crate) fn open_notice(&mut self, route: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((instance, session)) = desktop::routed(route) else {
            self.close_peek(cx);
            self.leave_host(cx);
            self.navigate_to(route, window, cx);
            return;
        };
        let Some((host, view)) = self.notice_owner(instance, cx) else {
            self.error = Some(t!("通知来自已断开的电脑，请重新连接后查看").to_owned());
            cx.notify();
            return;
        };
        self.close_peek(cx);
        self.show_host(host, None, window, cx);
        view.update(cx, |w, cx| {
            w.settle_hosts(window, cx);
            w.navigate_to(session, window, cx);
        });
    }

    fn watching_on(&self, instance: &str, cx: &gpui::App) -> Option<String> {
        desktop::watched(cx, |path| {
            self.hosts.views.iter().any(|(_, view)| {
                let store = &view.read(cx).store;
                store.socket() == path && store.workspace_instance() == Some(instance)
            })
        })
    }

    pub(super) fn notify_machine(
        &mut self,
        host: &str,
        view: &Entity<Workbench>,
        cx: &mut Context<Self>,
    ) {
        let w = view.read(cx);
        let Some(instance) = w.store.workspace_instance() else {
            return;
        };
        if hosts::embedded_link(&w.store) != Link::Online
            || self.store.instance() == Some(instance)
            || !self
                .machine_index(host)
                .is_some_and(|i| self.listed_machine(i))
        {
            return;
        }
        let settings = &w.workspace.settings;
        if !settings.notifications && !settings.sound {
            self.hosts.notices.remove(instance);
            return;
        }
        if self
            .hosts
            .notices
            .get(instance)
            .is_some_and(|last| last.revision >= w.workspace.revision)
        {
            return;
        }
        let after = Arc::new(w.workspace.clone());
        let instance = instance.to_owned();
        let Some(before) = self.hosts.notices.insert(instance.clone(), after.clone()) else {
            // The first snapshot on connect or resume is not news.
            let socket = self.store.socket().to_owned();
            cx.background_spawn(async move {
                // A failed lookup is retried on the claim, where an error can be shown.
                let _ = desktop::receiver(&socket);
            })
            .detach();
            return;
        };
        let watching = self.watching_on(&instance, cx);
        let source = desktop::Source::embedded(
            w.store.socket(),
            instance.clone(),
            host.to_owned(),
            self.store.socket(),
        );
        cx.spawn(async move |this, cx| {
            let (after, withdrawn, banners) = cx
                .background_spawn(async move {
                    let withdrawn = desktop::left(&before, &after);
                    let banners = desktop::entered(&before, &after, watching.as_deref());
                    (after, withdrawn, banners)
                })
                .await;
            let current = |session: &str, key: Option<&str>, cx: &gpui::App| {
                let Some(window) = this.upgrade() else {
                    return false;
                };
                let window = window.read(cx);
                let Some((_, owner)) = window.notice_owner(&instance, cx) else {
                    return false;
                };
                let w = &owner.read(cx).workspace;
                let row = w.agent_sessions.iter().find(|s| s.id == session);
                let fact = row.and_then(|s| desktop::fact(w, s));
                if key.is_none() {
                    return fact.is_none();
                }
                w.settings.notifications == after.settings.notifications
                    && w.settings.sound == after.settings.sound
                    && fact.as_ref().map(|(id, ..)| id.as_str()) == key
                    && window.watching_on(&instance, cx).is_none_or(|watched| {
                        row.and_then(|s| s.terminal.as_deref()) != Some(&watched)
                    })
            };
            cx.update(|cx| {
                for session in withdrawn {
                    if current(&session, None, cx) {
                        desktop::withdraw(&instance, &session);
                    }
                }
            });
            for banner in banners {
                source
                    .post(
                        banner,
                        &after.settings,
                        |b, cx| current(&b.session, Some(&b.key), cx),
                        cx,
                    )
                    .await;
            }
        })
        .detach();
    }
}
