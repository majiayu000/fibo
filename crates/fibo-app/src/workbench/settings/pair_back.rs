//! 「也配反方向」 on a computer reached through the relay (todo e86080e7). Pairing is one way
//! (docs/decisions/2026-11-27-computers-over-relay.md): this machine sees that one, and that
//! one does not see this one until the user asks. Asked, this machine pairs that one as a
//! computer here, as `fibo remote pair --computer` would, and has that one's host join the
//! link over the way this window already reaches it, as `fibo remote join` there would.
use super::*;
use fibo_core::protocol::{RemoteChange, RemoteStatus, Reply, Request};

/// Where 「也配反方向」 is for one machine.
pub(in crate::workbench) enum PairBack {
    Busy,
    Said(String),
}

/// Whether `host` already sees this machine: a computer paired here under its name, as the
/// button and `fibo remote pair --computer --name <host>` both name it.
fn sees_this(remote: &RemoteStatus, host: &str) -> bool {
    (remote.devices.iter()).any(|d| d.is_computer() && d.name == host)
}

/// What a host that does not know a request answers (client.rs `request_frame`).
fn unknown_request(error: &str) -> bool {
    error.contains("unknown variant")
}

/// The words for a step that failed: `here` this machine's host, else that machine's.
fn failed(host: &str, here: bool, error: &str) -> String {
    match (here, unknown_request(error)) {
        (true, true) => t!("这台的 Fibo 后台还是旧版本：重启 Fibo 后再点").into(),
        (false, true) => t!(
            "「{host}」上的 Fibo 太旧，不认识这个请求：先在那台更新 Fibo 再点。没有配上，这台什么也没改",
            host
        ),
        (true, false) => t!("没有配上：{error}", error),
        (false, false) => t!(
            "「{host}」没有接受：{error}。没有配上，这台什么也没改",
            host,
            error
        ),
    }
}

fn reply_text(reply: std::io::Result<Reply>) -> Result<String, String> {
    match reply {
        Ok(Reply::Text(text)) => Ok(text),
        Ok(Reply::Error(e)) => Err(e),
        Ok(other) => Err(format!("{other:?}")),
        Err(e) => Err(e.to_string()),
    }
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
        if sees_this(&self.remote, host) {
            return (
                t!("两边都配好了：这台能看「{host}」，它也能看这台", host),
                None,
            );
        }
        let words = t!(
            "这台能看「{host}」，它还看不了这台。点「也配反方向」让它也能看、操作这台",
            host
        );
        let busy = matches!(state, Some((_, PairBack::Busy)));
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
    /// Pairs `host` here and has it join, through the way this window reaches it. When it
    /// cannot join, the pairing made here is taken back, so nothing is left half done.
    pub(super) fn pair_back(
        &mut self,
        host: String,
        view: Entity<SettingsView>,
        cx: &mut Context<Self>,
    ) {
        let pair = cx.background_spawn(
            self.store
                .send(Request::RemotePairComputer { name: host.clone() }),
        );
        // Settings closed meanwhile: the outcome is dropped, and the row reads the devices.
        let view = view.downgrade();
        cx.spawn(async move |this, cx| {
            let said = match reply_text(pair.await) {
                Err(e) => failed(&host, true, &e),
                Ok(link) => {
                    let join = this.update(cx, |this, cx| {
                        let there = this.machine_view_by_host(&host)?;
                        let request = Request::RemoteJoin {
                            link: link.clone(),
                            name: None,
                        };
                        Some(cx.background_spawn(there.read(cx).store.send(request)))
                    });
                    let joined = match join {
                        Ok(Some(task)) => reply_text(task.await),
                        _ => Err(t!("这台还没连上它").into()),
                    };
                    match joined {
                        Ok(_) => t!("配好了：「{host}」现在也能看、操作这台", host),
                        Err(e) => {
                            let device = fibo_remote::link::Link::parse(&link).map(|l| l.device);
                            if let Ok(device) = device {
                                let undo = this.update(cx, |this, cx| {
                                    cx.background_spawn(this.store.send(Request::RemoteDevice {
                                        device,
                                        change: RemoteChange::Revoke,
                                    }))
                                });
                                if let Ok(undo) = undo {
                                    let _ = undo.await;
                                }
                            }
                            failed(&host, false, &e)
                        }
                    }
                }
            };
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

    /// An older host refuses the join as an unknown request: the row says so in words and
    /// that nothing was paired, rather than showing serde's error or nothing at all.
    #[test]
    fn an_older_machine_is_told_in_words() {
        let old = "unsupported or invalid request: unknown variant `RemoteJoin`, expected one of …";
        let said = failed("agentos", false, old);
        assert!(said.contains("太旧"), "{said}");
        assert!(!said.contains("unknown variant"), "{said}");
        assert!(failed("agentos", true, old).contains("重启"));
        assert!(failed("agentos", false, "busy").contains("busy"));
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
        assert!(!sees_this(&remote, "agentos"));
        remote.devices.push(device("agentos", ""));
        assert!(!sees_this(&remote, "agentos"), "a phone of that name");
        remote.devices.push(device("agentos", "computer"));
        assert!(sees_this(&remote, "agentos"));
    }
}
