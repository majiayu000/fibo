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
        // Only the transition into a new event schedules a banner. Give a short
        // disconnect one more chance, keeping the same host and receipt key.
        // Never bypass a duplicate or stale verdict, even after a lost reply.
        let start = std::time::Instant::now();
        let first = self.try_claim(banner, approval);
        if let Err(e) = &first
            && start.elapsed() < Duration::from_secs(2)
        {
            log::debug!("retrying desktop notification claim: {e}");
            std::thread::sleep(Duration::from_millis(250));
            return self.try_claim(banner, approval);
        }
        first
    }

    fn try_claim(&self, banner: &Banner, approval: bool) -> std::io::Result<Reply> {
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

    fn missed(&self, error: &std::io::Error, cx: &mut App) {
        let host = self.remote.as_ref().map_or(t!("本机"), |r| r.name.as_str());
        log::warn!("desktop notification claim failed ({host}): {error}");
        // A missed event is not a persistent connection fault. Leave other
        // diagnostics alone, including ones that arrive while this is visible.
        if cx.try_global::<Status>().is_some_and(|s| !s.0.is_empty()) {
            return;
        }
        // Both window layouts split the tooltip from the label at this separator.
        let message = format!("{}{}{host} · {error}", t!("本次桌面提醒未送达"), '：');
        cx.set_global(Status(message.clone()));
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_secs(8)).await;
            cx.update(|cx| {
                if cx.global::<Status>().0 == message {
                    cx.set_global(Status::default());
                }
            });
        })
        .detach();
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
                    self.missed(&e, cx);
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

    fn banner() -> Banner {
        Banner {
            session: "session".into(),
            key: "question".into(),
            title: "title".into(),
            body: "body".into(),
            urgent: true,
            approval: false,
        }
    }

    #[test]
    fn a_dropped_greeting_does_not_lose_the_notification() {
        let dir = std::env::temp_dir().join(format!("fb-note-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("s");
        let listener = fibo_platform::local::Listener::bind(&socket).unwrap();
        let host = std::thread::spawn(move || {
            let mut first = listener.accept().unwrap();
            receive::<Request>(&mut first).unwrap();
            drop(first);
            for claimed in [true, false] {
                let mut stream = listener.accept().unwrap();
                receive::<Request>(&mut stream).unwrap();
                send(
                    &mut stream,
                    CONTROL,
                    &Reply::Hello {
                        major: MAJOR,
                        instance: "home".into(),
                        build: Default::default(),
                    },
                )
                .unwrap();
                let request = receive::<Request>(&mut stream).unwrap();
                assert!(
                    matches!(request, Request::ClaimNotification { session, key, desktop: None, approval: false }
                    if session == "session" && key == "question")
                );
                send(&mut stream, CONTROL, &Reply::NotificationClaimed(claimed)).unwrap();
            }
        });
        let source = Source::primary(&socket);
        for expected in [true, false] {
            let reply = source.claim(&banner(), false).unwrap();
            assert!(matches!(reply, Reply::NotificationClaimed(got) if got == expected));
        }
        host.join().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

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
    fn a_missed_banner_expires_without_erasing_other_diagnostics(cx: &mut gpui::TestAppContext) {
        let source = Source::embedded(
            Path::new("remote"),
            "host".into(),
            "studio".into(),
            Path::new("home"),
        );
        let miss = |cx: &mut App| source.missed(&std::io::Error::other("offline"), cx);
        let status = |cx: &mut App| cx.global::<Status>().0.clone();
        cx.update(miss);
        cx.run_until_parked();
        assert!(cx.update(status).contains("studio · offline"));
        cx.background_executor.advance_clock(Duration::from_secs(9));
        cx.run_until_parked();
        assert!(cx.update(status).is_empty());

        cx.update(miss);
        cx.run_until_parked();
        cx.update(|cx| cx.set_global(Status("other".into())));
        cx.update(miss);
        cx.background_executor.advance_clock(Duration::from_secs(9));
        cx.run_until_parked();
        assert_eq!(cx.update(status), "other");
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
