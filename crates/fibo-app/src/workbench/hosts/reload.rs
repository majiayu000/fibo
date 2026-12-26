//! Keep unchanged connections and retire the targets owned by removed routes.
use super::*;
use crate::machines::Remote;

impl Workbench {
    pub(in crate::workbench) fn reload_machines(&mut self, cx: &mut Context<Self>) {
        self.replace_machines(Self::start_machines(&self.host), cx);
    }
    pub(in crate::workbench) fn replace_machines(
        &mut self,
        fresh: Vec<Remote>,
        cx: &mut Context<Self>,
    ) {
        let mut old = std::mem::take(&mut self.machines);
        self.machines = fresh
            .into_iter()
            .map(|remote| {
                // Reach machines with a changed route from scratch.
                match old.iter().position(|m| m.same_way(&remote)) {
                    Some(i) => {
                        let kept = old.remove(i);
                        let spec = crate::sync::lock(&remote.view).spec.clone();
                        crate::sync::lock(&kept.view).spec = spec;
                        kept
                    }
                    None => remote,
                }
            })
            .collect();
        for removed in old {
            let host = crate::sync::lock(&removed.view).spec.host.clone();
            self.hosts
                .outcomes
                .retain(|_, pending| !pending.belongs_to(&removed));
            drop(removed);
            let (close_peek, close_menu) = crate::workbench::machines::retire_remote_targets(
                self.peek
                    .as_ref()
                    .and_then(|p| p.remote.as_ref())
                    .map(|r| r.machine.as_str()),
                self.session_menu_host(),
                &host,
            );
            if close_peek {
                self.close_peek(cx);
            }
            if close_menu {
                self.layout.session_menu = None;
            }
            self.forget_sidebar_controls(&host, cx);
            self.nav.trail.retire_host(&host);
            self.search.retire_remote(&host);
            self.overview.forget_host_space(&host);
            if self.hosts.behind_board.as_ref() == Some(&host) {
                self.hosts.behind_board = None;
            }
            if self.sidebar.machine_scope.as_deref() == Some(&host) {
                self.sidebar.machine_scope = None;
            }
            if self.sidebar.filtered_space(Some(&host)).is_some() {
                self.sidebar.space_filter = None;
            }
            if self.hosts.showing.as_ref() == Some(&host) {
                self.leave_host(cx);
            }
            self.hosts.views.retain(|(h, _)| h != &host);
            self.hosts.opening.retain(|(h, attempt)| {
                if h != &host {
                    return true;
                }
                attempt.cancel();
                false
            });
            if self.hosts.wanted.as_ref().is_some_and(|(h, _)| h == &host) {
                self.hosts.wanted = None;
            }
            crate::attach::forget(&host);
            crate::machines::set_latency(&host, None);
        }
        self.hosts.reach_again = true;
        self.refresh_remote_waiting();
    }
}
