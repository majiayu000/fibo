//! 「也配反方向」 on a computer reached through the relay (todo e86080e7). Pairing is one way
//! (docs/decisions/2026-11-27-computers-over-relay.md): this machine sees that one, and that
//! one does not see this one until the user asks. Asked, this machine pairs that one as a
//! computer here, as `fibo remote pair --computer` would, and has that one's host join the
//! link over the way this window already reaches it, as `fibo remote join` there would.
use super::*;
use fibo_core::delivery::{Settled, attempt, attempt_on};
use fibo_core::protocol::{RemoteChange, RemoteStatus, Reply, Request};

/// Where 「也配反方向」 is for one machine.
pub(in crate::workbench) enum PairBack {
    Busy,
    Said(String),
}

/// A local record is created before the other computer even sees the link.
fn pairing_note(remote: &RemoteStatus, host: &str) -> Option<String> {
    if remote.devices_error.is_some() {
        return Some(t!("配对状态未知").into());
    }
    let mut records = remote
        .devices
        .iter()
        .filter(|d| d.is_computer() && d.name == host)
        .peekable();
    records.peek()?;
    let seen = records.any(|d| {
        d.role == "full"
            && (d.last_seen.is_some() || remote.live.online.iter().any(|p| p.device == d.id))
    });
    Some(if seen {
        t!("两边都配好了：本机能看「{host}」，它也能看本机", host)
    } else {
        t!(
            "本机有「{host}」的配对记录，尚未确认它能连回本机。请在本机窗口的已配对设备中核对。",
            host
        )
    })
}

/// What a host that does not know a request answers (client.rs `request_frame`).
fn unknown_request(error: &str) -> bool {
    error.contains("unknown variant")
}

/// A lost reply can leave a record even when we never received its device ID.
fn unconfirmed(host: &str) -> String {
    t!(
        "本机的撤销结果待确认。请在本机窗口的已配对设备中核对「{host}」，必要时取消配对。",
        host
    )
}

/// The two hosts have different jobs. Keep the whole exchange on the background
/// executor, including cleanup if the panel closes or the displayed route changes.
fn pair_with(
    host: &str,
    mut here: impl FnMut(&Request) -> Settled,
    there: impl FnOnce(&Request) -> Settled,
) -> String {
    let link = match here(&Request::RemotePairComputer {
        name: host.to_owned(),
    }) {
        Settled::Confirmed(Reply::Text(link)) => link,
        Settled::Refused(e) if unknown_request(&e) => {
            return t!("这台的 Fibo 后台还是旧版本：重启 Fibo 后再点").into();
        }
        failure => {
            let error = failure
                .words()
                .unwrap_or_else(|| t!("后台没有返回文字").into());
            if matches!(
                failure,
                Settled::Unknown { sent: true, .. } | Settled::Confirmed(_)
            ) {
                return format!("{error} {}", unconfirmed(host));
            }
            return t!("没有配上：{error}", error);
        }
    };
    let Ok(device) = fibo_remote::link::Link::parse(&link).map(|l| l.device) else {
        return unconfirmed(host);
    };
    let joined = there(&Request::RemoteJoin { link, name: None });
    if matches!(joined, Settled::Confirmed(Reply::Text(_))) {
        return t!("「{host}」已接受本机的反向配对。", host);
    }
    let error = joined
        .words()
        .unwrap_or_else(|| t!("后台没有返回文字").into());
    let why = if unknown_request(&error) {
        t!(
            "「{host}」上的 Fibo 太旧，请先在那台电脑上更新 Fibo。",
            host
        )
    } else {
        t!("未能确认「{host}」已加入：{error}", host, error)
    };
    let undo = here(&Request::RemoteDevice {
        device,
        change: RemoteChange::Revoke,
    });
    let outcome = match undo {
        Settled::Confirmed(Reply::Ok) => t!("本机已撤销这次配对。").to_owned(),
        _ => unconfirmed(host),
    };
    format!("{why} {outcome}")
}

impl SettingsView {
    /// What a machine row says about the other direction, and its button.
    pub(super) fn pair_back_parts(
        &self,
        index: usize,
        host: &str,
        cx: &Context<Self>,
    ) -> (String, Option<gpui::Stateful<gpui::Div>>) {
        let state = self.pair_back.as_ref().filter(|(h, _)| h == host);
        if let Some((_, PairBack::Said(said))) = state {
            return (said.clone(), None);
        }
        let Some(owner) = self.machine_owner(cx) else {
            return (
                t!("请在本机窗口的「设置 › 手机与远程」里配反方向。").into(),
                None,
            );
        };
        let busy = matches!(state, Some((_, PairBack::Busy)));
        if !busy && let Some(note) = pairing_note(&owner.read(cx).store.recognition().remote, host)
        {
            return (note, None);
        }
        let words = t!(
            "本机能看「{host}」。点「也配反方向」让它也能看、操作本机。",
            host
        );
        let host = host.to_owned();
        let button = secondary(
            ("machine-pair-back", index),
            if busy {
                t!("正在配…")
            } else {
                t!("也配反方向")
            },
        )
        .when(busy, |b| b.opacity(0.5))
        .on_click(cx.listener(move |this, _, _, cx| {
            if matches!(this.pair_back, Some((_, PairBack::Busy))) {
                return;
            }
            this.pair_back = Some((host.clone(), PairBack::Busy));
            cx.emit(SettingsAction::PairBack(host.clone()));
            cx.notify();
        }));
        (words, Some(button))
    }
}

impl Workbench {
    pub(super) fn pair_back(
        &self,
        host: String,
        view: Entity<SettingsView>,
        cx: &mut Context<Self>,
    ) {
        // Bind the join to the existing connection before minting the local link.
        // A name reused while pairing must never redirect that link to a new host.
        let peer = self.machine_view_by_host(&host).and_then(|v| {
            let store = &v.read(cx).store;
            if store.link_down() {
                return None;
            }
            Some((
                store.socket().to_owned(),
                store.workspace_instance()?.to_owned(),
            ))
        });
        let here = self.store.socket().to_owned();
        let pair = cx.background_spawn(async move {
            let said = match peer {
                Some((there, instance)) => pair_with(
                    &host,
                    |request| attempt(&here, request),
                    |request| attempt_on(&there, &instance, request),
                ),
                None => t!("本机还没连上「{host}」，请连接后再配对。", host),
            };
            (host, said)
        });
        let view = view.downgrade();
        cx.spawn(async move |_, cx| {
            let (host, said) = pair.await;
            let _ = view.update(cx, |v, cx| {
                v.pair_back = Some((host, PairBack::Said(said)));
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::protocol::RemoteDevice;
    use fibo_remote::{link::Link, secure::Code};

    fn link() -> String {
        Link {
            relay: "https://relay.invalid".into(),
            alts: vec![],
            code: Code::generate().unwrap(),
            device: "new-device".into(),
            key: Code::generate().unwrap(),
            machine: "a".into(),
            name: "here".into(),
        }
        .text()
    }

    fn rejected(reason: &str, undo: Settled) -> String {
        let mut undo = Some(undo);
        let said = pair_with(
            "agentos",
            |request| match request {
                Request::RemotePairComputer { name } if name == "agentos" => {
                    Settled::Confirmed(Reply::Text(link()))
                }
                Request::RemoteDevice {
                    device,
                    change: RemoteChange::Revoke,
                } if device == "new-device" => undo.take().unwrap(),
                _ => panic!("unexpected local request"),
            },
            |request| {
                let Request::RemoteJoin { link, name: None } = request else {
                    panic!("expected a join")
                };
                assert_eq!(Link::parse(link).unwrap().machine, "a");
                Settled::Refused(reason.into())
            },
        );
        assert!(undo.is_none(), "the new record must be revoked");
        said
    }

    #[test]
    fn an_older_machine_is_told_in_words() {
        let old = "unsupported or invalid request: unknown variant `RemoteJoin`, expected one of …";
        let said = rejected(old, Settled::Confirmed(Reply::Ok));
        assert!(said.contains("太旧") && said.contains("已撤销"), "{said}");
        assert!(!said.contains("unknown variant"), "{said}");
        let said = pair_with(
            "agentos",
            |_| Settled::Refused(old.into()),
            |_| panic!("no join"),
        );
        assert!(said.contains("重启"));
        assert!(rejected("busy", Settled::Confirmed(Reply::Ok)).contains("busy"));
    }

    #[test]
    fn only_the_revoke_receipt_confirms_cleanup() {
        for undo in [
            Settled::Refused("busy".into()),
            Settled::Unknown {
                sent: true,
                error: std::io::Error::other("lost reply"),
            },
            Settled::Confirmed(Reply::Text("unexpected".into())),
        ] {
            let said = rejected("join refused", undo);
            assert!(
                said.contains("join refused") && said.contains("待确认"),
                "{said}"
            );
            assert!(!said.contains("已撤销") && !said.contains("什么也没改"));
        }
        let said = pair_with(
            "agentos",
            |_| Settled::Confirmed(Reply::Text("bad link".into())),
            |_| panic!("invalid link"),
        );
        assert!(said.contains("待确认") && !said.contains("bad link"));
    }

    #[test]
    fn an_accepted_join_is_never_revoked() {
        let said = pair_with(
            "agentos",
            |request| {
                assert!(
                    matches!(request, Request::RemotePairComputer { name } if name == "agentos")
                );
                Settled::Confirmed(Reply::Text(link()))
            },
            |request| {
                assert!(matches!(request, Request::RemoteJoin { .. }));
                Settled::Confirmed(Reply::Text("joined".into()))
            },
        );
        assert!(said.contains("已接受"));
    }

    #[test]
    fn the_other_direction_is_known_by_a_computer_paired_under_its_name() {
        let device = |name: &str, kind: &str| RemoteDevice {
            id: "d".into(),
            name: name.into(),
            role: "full".into(),
            paired: 0,
            last_seen: None,
            kind: kind.into(),
        };
        let mut remote = RemoteStatus::default();
        assert!(pairing_note(&remote, "agentos").is_none());
        remote.devices.push(device("agentos", ""));
        assert!(
            pairing_note(&remote, "agentos").is_none(),
            "a phone of that name"
        );
        remote.devices.push(device("agentos", "computer"));
        let note = pairing_note(&remote, "agentos").unwrap();
        assert!(note.contains("尚未确认") && !note.contains("两边都配好了"));
        remote.devices[1].last_seen = Some(1);
        assert!(
            pairing_note(&remote, "agentos")
                .unwrap()
                .contains("两边都配好了")
        );
        remote.devices_error = Some("unreadable".into());
        assert_eq!(pairing_note(&remote, "agentos").unwrap(), "配对状态未知");
    }

    #[cfg(all(debug_assertions, feature = "visual-test"))]
    #[gpui::test]
    fn pair_back_uses_the_local_window_even_over_a_remote_workspace(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let far = crate::workbench::tests::bench(cx, "far", Workspace::default());
        let socket = std::env::temp_dir().join(id()).join("workbench.sock");
        crate::attach::as_far(&socket, || {
            far.update(cx, |w, _| {
                w.host = crate::attach::Host::of(&socket);
                w.hosts.embedded = true;
                let mut status = RecognitionStatus::default();
                status.remote.devices_error = Some("remote device list unavailable".into());
                w.store.set_recognition(status, 0);
            })
        });
        let (_local, panel) = cx.update(|window, cx| {
            let local = window.replace_root(cx, |window, cx| {
                let (tx, _) = futures::channel::mpsc::unbounded();
                let store = Store::new(std::env::temp_dir().join(id()).join("workbench.sock"), tx);
                Workbench::initial(
                    Default::default(),
                    store,
                    Workspace::default(),
                    Nav::default(),
                    Search::new(window, cx),
                    cx,
                )
            });
            local.update(cx, |w, cx| {
                w.hosts.views.push(("far".into(), far.clone()));
                w.hosts.showing = Some("far".into());
                w.show_settings(window, cx);
            });
            let panel = far.read(cx).settings.clone().unwrap();
            panel.update(cx, |v, cx| {
                assert_eq!(v.machine_owner(cx).unwrap(), local);
                assert!(v.remote.devices_error.is_some());
                assert!(
                    v.pair_back_parts(0, "far", cx).1.is_some(),
                    "only the local device list applies"
                );
            });
            far.update(cx, |w, cx| {
                w.settings = None;
                w.hosts.embedded = false;
                w.show_settings(window, cx);
            });
            let standalone = far.read(cx).settings.clone().unwrap();
            standalone.update(cx, |v, cx| {
                let (words, button) = v.pair_back_parts(0, "far", cx);
                assert!(button.is_none() && words.contains("本机窗口"));
            });
            window.replace_root(cx, |_, _| gpui::EmptyView);
            (local, panel)
        });
        // Only the local workbench has a route to "far". Its isolated socket is
        // deliberately absent, so the first request must stop at local delivery.
        panel.update(cx, |_, cx| cx.emit(SettingsAction::PairBack("far".into())));
        cx.run_until_parked();
        panel.read_with(cx, |v, _| {
            let Some((_, PairBack::Said(said))) = &v.pair_back else {
                panic!("missing pairing result")
            };
            assert!(said.contains("没发出去"), "{said}");
        });
    }
}
