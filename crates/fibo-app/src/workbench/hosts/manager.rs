//! A manager already on duty on this or another computer can be linked into this window.
//! Only attach to it. Never start a host, take it over or create a second manager.
use super::*;

const DUTY: &str = "local:manager";

fn read_manager(socket: &Path) -> std::io::Result<Workspace> {
    match rpc(socket, &Request::Workspace)? {
        Reply::Workspace(w) if matches!(w.manager(), Manager::Up { .. }) => Ok(w),
        Reply::Error(e) => Err(std::io::Error::other(e)),
        _ => Err(std::io::Error::other(t!("值守总管没有在运行"))),
    }
}

impl Workbench {
    pub(in crate::workbench) fn linked_manager(&self) -> bool {
        self.hosts.linked_manager
    }

    pub(in crate::workbench) fn open_linked_manager(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.hosts.embedded || self.host.attached() {
            return false;
        }
        if let Some(view) = self.machine_view_by_host(DUTY) {
            self.draw_manager(view, cx);
            return true;
        }
        let Some(root) = self.store.socket().parent() else {
            return false;
        };
        let link = root.join("manager-host");
        if !link.is_symlink() {
            return false;
        }
        if self.hosts.wanted.as_ref().is_some_and(|(h, _)| h == DUTY) {
            return true;
        }
        self.hosts.wanted = Some((DUTY.into(), None));
        let reach = cx.background_spawn(async move {
            let socket = link.canonicalize()?.join("workbench.sock");
            read_manager(&socket).map(|w| (socket, w))
        });
        cx.spawn_in(window, async move |this, cx| {
            let reached = reach.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.hosts.wanted.as_ref().is_some_and(|(h, _)| h == DUTY) {
                    return;
                }
                this.cancel_host_pick();
                match reached {
                    Ok((socket, workspace)) => {
                        let view = cx.new(|cx| Workbench::embedded(socket, workspace, window, cx));
                        this.subscribe_host(&view, window, cx);
                        this.hosts.views.push((DUTY.into(), view.clone()));
                        this.draw_manager(view, cx);
                    }
                    Err(e) => {
                        this.error = Some(t!(
                            "暂时连不上正在值守的总管，请稍后再点「总管」重试。{e}",
                            e
                        ));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        true
    }

    fn draw_manager(&mut self, view: Entity<Workbench>, cx: &mut Context<Self>) {
        self.draw_host(DUTY.into(), cx);
        view.update(cx, |w, cx| {
            w.hosts.linked_manager = true;
            w.show_manager(cx);
        });
        cx.notify();
    }
}
