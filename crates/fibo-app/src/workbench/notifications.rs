//! An embedded workspace already has a subscription. Observe its accepted snapshots
//! once per host, independent of the selected space, sidebar layout and foreground tab.
use super::*;
use crate::{desktop, machines::Link};
use std::sync::Arc;

const ROUTE_PENDING: &str = tk!("会话还没载入，载入后自动打开");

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
        // Even a second click on the current session supersedes a pending one.
        self.cancel_host_pick();
        self.cancel_pending_notice(cx);
        if !self.open_loaded_notice(route, true, window, cx) {
            self.pending_route = Some((route.to_owned(), self.spot(cx)));
            self.error = Some(fibo_core::i18n::say(ROUTE_PENDING).into());
        }
    }

    pub(super) fn open_pending_route(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((route, from)) = self.pending_route.take() else {
            return;
        };
        if self.spot(cx) == from && !self.open_loaded_notice(&route, false, window, cx) {
            self.pending_route = Some((route, from));
        } else {
            self.cancel_pending_notice(cx);
        }
    }

    /// Cancel at the user's choice. An editor can open and close between two
    /// window frames without ever changing the visible tab or the focused pane.
    pub(super) fn cancel_pending_notice(&mut self, cx: &mut Context<Self>) {
        if self.hosts.embedded {
            cx.emit(hosts::HostEvent::CancelPendingNotice);
            return;
        }
        self.pending_route = None;
        if self.error.as_deref() == Some(fibo_core::i18n::say(ROUTE_PENDING)) {
            self.error = None;
            cx.notify();
        }
    }

    /// Only the window knows the visible route, so it owns the wait and the return
    /// point. A missing session needs a refresh of just its own workspace, once.
    fn open_loaded_notice(
        &mut self,
        route: &str,
        refresh: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (id, owner) = if let Some((instance, id)) = desktop::routed(route) {
            let Some(owner) = self.notice_owner(instance, cx) else {
                self.error = Some(t!("通知来自已断开的电脑，请重新连接后查看").to_owned());
                cx.notify();
                return true;
            };
            (id, Some(owner))
        } else {
            (route, None)
        };
        let target = owner.as_ref().map_or(&*self, |(_, view)| view.read(cx));
        let Some(session) = target
            .workspace
            .agent_sessions
            .iter()
            .find(|s| s.id == id)
            .cloned()
        else {
            if refresh {
                if let Some((_, view)) = owner {
                    view.update(cx, |w, cx| w.request(Request::Workspace, cx));
                } else {
                    self.request(Request::Workspace, cx);
                }
                cx.notify();
            }
            return false;
        };

        let space = target.workspace.session_space(&session).map(str::to_owned);
        let index = owner
            .as_ref()
            .and_then(|(host, _)| self.machine_index(host));
        let from = self.spot(cx);
        let here = self.here_key(cx);
        self.close_peek(cx);
        self.reveal_machine(index, space.as_deref());
        if let Some((host, view)) = owner {
            self.show_host(host, None, window, cx);
            view.update(cx, |w, cx| {
                w.settle_hosts(window, cx);
                w.show_notice(&session, window, cx);
            });
        } else {
            self.show_notice(&session, window, cx);
        }
        if let Some(key) = self.here_key(cx) {
            self.nav.trail.jump(from, here.as_deref(), &key);
            self.note_landed();
        }
        true
    }

    fn show_notice(&mut self, session: &AgentSession, window: &mut Window, cx: &mut Context<Self>) {
        self.go(Navigate::Notification, cx);
        self.search.hide();
        self.enter_card(session, window, cx);
        // Report actual selected layout and focused pane, not a queued route intent.
        if !self.nav.overview()
            && let Some(terminal) = live_terminal(&self.workspace, session)
            && self.nav.focused.as_deref() == Some(terminal.id.as_str())
            && let Some(tab) = self.workspace.terminal_tab(&terminal.id)
            && self.nav.tab.as_deref() == Some(tab.id.as_str())
            && let Some(pane) = self.layout.panes.get(&terminal.id)
            && pane.focus_handle(cx).is_focused(window)
        {
            crate::desktop::route_applied(&session.id, &terminal.id, &tab.id);
        }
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
        // Keep the baseline even when alerts are muted. Existing notifications
        // still need withdrawing when their session no longer asks for attention.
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
                    let mut banners = desktop::entered(&before, &after, watching.as_deref());
                    // Another computer's 总管 has no page in this window for a click to open.
                    banners.retain(|b| {
                        (after.agent_sessions.iter())
                            .find(|s| s.id == b.session)
                            .is_none_or(|s| !after.is_manager(s))
                    });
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

#[cfg(all(test, feature = "visual-test"))]
#[gpui::test]
fn a_muted_machine_advances_its_baseline_and_withdraws_resolved_questions(
    cx: &mut gpui::TestAppContext,
) {
    use super::tests::bench;
    use crate::machines::{Remote, Spec};
    let cx = cx.add_empty_window();
    let here = bench(cx, "here", Workspace::default());
    let before = fibo_core::sample::every_state();
    let mut after = before.clone();
    after.revision += 1;
    after.settings.notifications = false;
    after.settings.sound = false;
    after.agent_sessions.retain(|s| s.id != "waiting");
    assert!(desktop::entered(&before, &after, None).is_empty());
    assert_eq!(desktop::left(&before, &after), ["waiting"]);
    let far = bench(cx, "far", after);
    here.update(cx, |w, cx| {
        w.machines.push(Remote::new(Spec::new("far".into())));
        w.hosts.notices.insert("far".into(), Arc::new(before));
        w.notify_machine("far", &far, cx);
        assert_eq!(
            w.hosts.notices["far"].revision,
            far.read(cx).workspace.revision
        );
    });
}
