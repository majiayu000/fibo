//! Notification Center gives us a string for a click and a separate string for
//! Allow Once. Neither can supply a socket. Resolve the issuing instance in the
//! live window before navigating or sending an approval.
use super::*;
use std::path::PathBuf;

/// One receiver per app process. Resolve its stable id while connecting, so
/// displaying a remote alert does not wait for the local host to be available.
pub(crate) fn receiver(socket: &Path) -> std::io::Result<String> {
    static RECEIVER: OnceLock<String> = OnceLock::new();
    if let Some(id) = RECEIVER.get() {
        return Ok(id.clone());
    }
    let Reply::Text(id) = rpc(socket, &Request::MachineId)? else {
        return Err(std::io::Error::other("unexpected MachineId reply"));
    };
    Ok(RECEIVER.get_or_init(|| id).clone())
}

pub(crate) fn watched(cx: &App, owns: impl FnOnce(&Path) -> bool) -> Option<String> {
    let (path, terminal) = cx.try_global::<Watching>()?.0.as_ref()?;
    owns(path).then(|| terminal.clone())
}

fn scoped(instance: &str, value: &str) -> String {
    format!("fibo-host:{instance}:{value}")
}

pub(crate) fn routed(value: &str) -> Option<(&str, &str)> {
    value.strip_prefix("fibo-host:")?.split_once(':')
}

pub(crate) fn withdraw(instance: &str, session: &str) {
    native::withdraw(&scoped(instance, session));
}

#[derive(Clone)]
pub(crate) struct Source {
    socket: PathBuf,
    remote: Option<Remote>,
}

#[derive(Clone)]
struct Remote {
    instance: String,
    name: String,
    desktop: PathBuf,
}

impl Source {
    pub(super) fn primary(socket: &Path) -> Self {
        Self {
            socket: socket.to_owned(),
            remote: None,
        }
    }

    pub(crate) fn embedded(socket: &Path, instance: String, name: String, desktop: &Path) -> Self {
        Self {
            socket: socket.to_owned(),
            remote: Some(Remote {
                instance,
                name,
                desktop: desktop.to_owned(),
            }),
        }
    }

    fn route(&self, value: &str) -> String {
        match &self.remote {
            None => value.to_owned(),
            Some(r) => scoped(&r.instance, value),
        }
    }

    fn claim(&self, banner: &Banner, approval: bool) -> std::io::Result<Reply> {
        let request = |desktop| Request::ClaimNotification {
            session: banner.session.clone(),
            key: banner.key.clone(),
            desktop,
            approval,
        };
        let Some(remote) = &self.remote else {
            return rpc(&self.socket, &request(None));
        };
        let id = receiver(&remote.desktop)?;
        fibo_core::delivery::attempt_on(&self.socket, &remote.instance, &request(Some(id)))
            .into_result()
    }

    pub(crate) async fn post(
        &self,
        banner: Banner,
        settings: &Settings,
        current: impl Fn(&Banner, &App) -> bool,
        cx: &mut gpui::AsyncApp,
    ) {
        let approval = native::APPROVAL_ACTION && settings.notifications && banner.approval;
        if !cx.update(|cx| current(&banner, cx)) {
            return;
        }
        let (banner, reply) = cx
            .background_spawn({
                let source = self.clone();
                async move {
                    let reply = source.claim(&banner, approval);
                    (banner, reply)
                }
            })
            .await;
        cx.update(|cx| {
            // An answer or a disconnect can beat the remote claim.
            if !current(&banner, cx) {
                return;
            }
            let (body, token) = match reply {
                Ok(Reply::NotificationClaimed(true)) if !settings.notifications => {
                    native::play_sound();
                    return;
                }
                Ok(Reply::NotificationClaimed(true)) => (banner.body, None),
                Ok(Reply::ApprovalNotification { token, subject }) if approval => {
                    (subject, Some(self.route(&token)))
                }
                Err(e) => {
                    cx.set_global(Status(t!("通知去重记录失败：{e}", e)));
                    return;
                }
                _ => return,
            };
            let title = match &self.remote {
                None => banner.title,
                Some(r) => format!("{} · {}", r.name, banner.title),
            };
            let route = self.route(&banner.session);
            #[cfg(feature = "visual-test")]
            if cx.has_global::<NoticeProbe>() {
                cx.global_mut::<NoticeProbe>().0.push((route, title));
                return;
            }
            native::notify(
                &route,
                &title,
                &body,
                settings.sound && banner.urgent,
                banner.approval,
                token.as_deref(),
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_clicks_and_allow_once_carry_the_issuing_instance() {
        let here = Source::primary(Path::new("home"));
        let there = |id: &str| {
            Source::embedded(
                Path::new("forward"),
                id.into(),
                "studio".into(),
                Path::new("home"),
            )
        };
        for target in ["agent:session:1", "one-use-action"] {
            let route = there("first").route(target);
            assert_eq!(routed(&route), Some(("first", target)));
            assert_ne!(route, there("replacement").route(target));
            assert_eq!(routed(&here.route(target)), None);
        }
    }

    #[cfg(feature = "visual-test")]
    #[gpui::test]
    fn the_same_terminal_id_elsewhere_does_not_silence_a_banner(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Watching(Some(("desk".into(), "pty".into()))));
            let on = |path: &str| watched(cx, |socket| socket == Path::new(path));
            assert_eq!(on("desk").as_deref(), Some("pty"));
            assert!(on("studio").is_none());
        });
    }
}
