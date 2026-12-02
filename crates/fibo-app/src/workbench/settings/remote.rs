//! 设置 › 手机与远程: phones on a relay, the operation log, and other machines.
use super::*;
use fibo_core::protocol::RemoteState;

pub(super) struct RemoteFields {
    pub(super) relay: Entity<Field>,
    relay_key: Entity<Field>,
    also: Entity<Field>,
    also_key: Entity<Field>,
    machine_field: Entity<Field>,
}

impl SettingsView {
    pub(super) fn prepare_remote(&mut self, cx: &mut Context<Self>) {
        if self.remote_fields.is_some() {
            return;
        }
        let relay = cx.new(|cx| {
            Field::new(t!("中继地址"), &self.remote.relay, cx)
                .compact()
                .placeholder("https://relay.example.com")
        });
        let relay_key = cx.new(|cx| {
            Field::new(t!("中继密钥"), "", cx)
                .compact()
                .placeholder(t!("可不填"))
        });
        cx.observe(&relay, |_, _, cx| cx.notify()).detach();
        let also = cx.new(|cx| {
            let saved = self.remote.also.first().map_or("", String::as_str);
            Field::new(t!("备用中继"), saved, cx)
                .compact()
                .placeholder(t!("可不填"))
        });
        let also_key = cx.new(|cx| {
            Field::new(t!("备用中继的密钥"), "", cx)
                .compact()
                .placeholder(t!("可不填"))
        });
        cx.observe(&also, |_, _, cx| cx.notify()).detach();
        cx.observe(&also_key, |_, _, cx| cx.notify()).detach();
        let machine_field = cx.new(|cx| {
            Field::new(t!("电脑"), "", cx)
                .compact()
                .placeholder(t!("ssh 主机名，例如 mac2"))
        });
        cx.observe(&machine_field, |_, _, cx| cx.notify()).detach();
        cx.observe(&relay_key, |_, _, cx| cx.notify()).detach();
        let (machines, machines_error) = match crate::machines::load() {
            Ok(machines) => (machines, None),
            Err(e) => (Vec::new(), Some(t!("没读到电脑配置：{e}", e))),
        };
        self.remote_fields = Some(RemoteFields {
            relay,
            relay_key,
            also,
            also_key,
            machine_field,
        });
        self.machines = machines;
        self.machines_error = machines_error;
    }

    fn remote_fields(&self) -> &RemoteFields {
        self.remote_fields
            .as_ref()
            .expect("prepared before rendering the remote page")
    }

    /// The key as typed: None leaves the saved one.
    fn typed_key(&self, cx: &gpui::App) -> Option<String> {
        Some(
            self.remote_fields()
                .relay_key
                .read(cx)
                .text
                .trim()
                .to_owned(),
        )
        .filter(|k| !k.is_empty())
    }
    /// 备用中继 as typed and its key; the key empty keeps the saved one.
    fn typed_also(&self, cx: &gpui::App) -> (String, Option<String>) {
        let key = self
            .remote_fields()
            .also_key
            .read(cx)
            .text
            .trim()
            .to_owned();
        let relay = self.remote_fields().also.read(cx).text.trim().to_owned();
        (relay, Some(key).filter(|k| !k.is_empty()))
    }
    /// What changes about 备用中继: None when nothing does, empty to remove it.
    fn also_change(&self, cx: &gpui::App) -> Option<Vec<fibo_core::protocol::RemoteRelay>> {
        let (relay, key) = self.typed_also(cx);
        let saved = self.remote.also.first().map_or("", String::as_str);
        if relay == saved && key.is_none() {
            return None;
        }
        Some(
            (!relay.is_empty())
                .then_some(fibo_core::protocol::RemoteRelay { relay, key })
                .into_iter()
                .collect(),
        )
    }
    /// 重新连接: the saved setting again, so every relay is dialed at once, including one
    /// that turned this machine away and waits to ask again.
    fn reconnect(&mut self, cx: &mut Context<Self>) {
        self.remote_error = None;
        cx.emit(SettingsAction::Remote {
            enabled: true,
            relay: self.remote.relay.clone(),
            key: None,
            also: None,
        });
    }
    /// One row per relay when there is more than one: which it is, its address, its state.
    fn relay_rows(&self) -> Vec<gpui::AnyElement> {
        let r = &self.remote;
        if r.live.relays.len() < 2 {
            return Vec::new();
        }
        r.live
            .relays
            .iter()
            .map(|x| {
                let (name, note) = if x.relay == r.relay {
                    (t!("主中继"), x.relay.clone())
                } else if r.moving.as_deref() == Some(&x.relay) || r.moving_earlier.contains(&x.relay) {
                    let note = if r.moving_left > 0 {
                        t!(
                            "{relay}：换地址前配对的 {n} 台还没连过；它们连上一次就会改走新地址，之后这台自动去掉",
                            relay = x.relay,
                            n = r.moving_left
                        )
                    } else {
                        t!("{relay}：手机都已改走新地址，下次启动时去掉", relay = x.relay)
                    };
                    (t!("旧中继"), note)
                } else {
                    (t!("备用中继"), x.relay.clone())
                };
                // The state in a word on the right; why, under the address, where it wraps.
                let (dot, text) = match x.state {
                    RemoteState::Connected => (super::phones::live_color(), t!("已连上")),
                    RemoteState::Failed => (Tone::Danger.dot(), t!("没连上")),
                    _ => (T::color(T::secondary()), t!("正在连…")),
                };
                let note = match x.state {
                    RemoteState::Connected => note,
                    _ if x.detail.is_empty() => note,
                    _ => format!("{note}\n{}", x.detail),
                };
                self.row(false, name, &note, status_dot(dot, text.into()))
                    .into_any_element()
            })
            .collect()
    }
    fn send_remote(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let relay = self.remote_fields().relay.read(cx).text.trim().to_owned();
        if enabled && relay.is_empty() {
            self.remote_error = Some(t!("先填中继地址"));
            cx.notify();
            return;
        }
        self.remote_error = None;
        let key = self.typed_key(cx);
        let also = self.also_change(cx);
        for field in [
            &self.remote_fields().relay_key,
            &self.remote_fields().also_key,
        ] {
            field.update(cx, |f, cx| {
                f.set_text("");
                cx.notify();
            });
        }
        cx.emit(SettingsAction::Remote {
            enabled,
            relay,
            key,
            also,
        });
    }
    pub(super) fn phones_page(&self, cx: &Context<Self>) -> gpui::Div {
        let r = &self.remote;
        let mut link = Vec::new();
        if self.shows(Page::Phones, t!("让手机连过来"), cx) {
            link.push(
                self.row(
                    true,
                    t!("让手机连过来"),
                    t!("这台电脑一直挂在中继上，配对过的手机在哪都能连过来；关掉后手机暂时连不上，配对还在。"),
                    switch("remote-on", r.enabled).on_click(cx.listener(|this, _, _, cx| {
                        let on = !this.remote.enabled;
                        this.send_remote(on, cx)
                    })),
                )
                .into_any_element(),
            );
        }
        if self.shows(Page::Phones, t!("中继地址"), cx) {
            let field = |f: &Entity<Field>| div().w(px(T::FORM_WIDTH * 0.6)).child(f.clone());
            link.push(
                self.row(
                    link.is_empty(),
                    t!("中继地址"),
                    t!("自己部署的 fibo-relay 地址（见 docs/relay/self-host.md）"),
                    field(&self.remote_fields().relay),
                )
                .into_any_element(),
            );
            link.push(
                self.row(
                    false,
                    t!("中继密钥"),
                    if r.keyed {
                        t!("已保存，不显示；要换就填新的")
                    } else {
                        t!("中继要求注册密钥时才填")
                    },
                    field(&self.remote_fields().relay_key),
                )
                .into_any_element(),
            );
            link.push(
                self.row(
                    false,
                    t!("备用中继"),
                    t!("可不填。填了以后电脑同时挂在两台中继上，手机走先连通的那台，一台断了另一台照常；清空就去掉"),
                    field(&self.remote_fields().also),
                )
                .into_any_element(),
            );
            link.push(
                self.row(
                    false,
                    t!("备用中继的密钥"),
                    if r.also_keyed {
                        t!("已保存，不显示；要换就填新的")
                    } else {
                        t!("中继要求注册密钥时才填")
                    },
                    field(&self.remote_fields().also_key),
                )
                .into_any_element(),
            );
            let typed = self.remote_fields().relay.read(cx).text.trim().to_owned();
            if typed != r.relay || self.typed_key(cx).is_some() || self.also_change(cx).is_some() {
                // A new main relay: the old one stays on until paired phones have moved.
                let moving = typed != r.relay && !r.relay.is_empty() && !r.devices.is_empty();
                link.push(
                    self.row(
                        false,
                        t!("改过的地址或密钥"),
                        if moving {
                            t!("保存后后台按新的设置重新连接；旧地址先留着，已配对的手机连上一次就会改走新地址，不用重新配对")
                        } else {
                            t!("保存后后台按新的设置重新连接")
                        },
                        secondary("remote-save", t!("保存")).on_click(cx.listener(
                            |this, _, _, cx| {
                                let on = this.remote.enabled;
                                this.send_remote(on, cx)
                            },
                        )),
                    )
                    .into_any_element(),
                );
            }
            let (dot, state) = super::phones::state_line(r);
            let all_up = r.live.state == RemoteState::Connected
                && (r.live.relays.iter()).all(|x| x.state == RemoteState::Connected);
            let control = status_dot(dot, state).when(r.enabled && !all_up, |d| {
                d.child(
                    secondary("remote-reconnect", t!("重新连接"))
                        .on_click(cx.listener(|this, _, _, cx| this.reconnect(cx))),
                )
            });
            link.push(
                self.row(false, t!("状态"), self.remote_error.unwrap_or(""), control)
                    .into_any_element(),
            );
            link.extend(self.relay_rows());
        }
        let mut phones = Vec::new();
        if self.shows(Page::Phones, t!("操作记录"), cx) {
            phones.push(
                self.row(
                    true,
                    t!("配对的手机"),
                    t!("在标题栏的手机按钮里配对、断开、改权限或取消配对"),
                    label(t!("{len} 台", len = r.devices.len())),
                )
                .into_any_element(),
            );
            phones.push(self.path_row(
                false,
                t!("操作记录"),
                self.runtime.as_ref().map(|r| r.join("remote-log.jsonl")),
                cx,
            ));
        }
        let machines = if self.shows(Page::Phones, t!("其他电脑"), cx) {
            self.machine_rows(cx)
        } else {
            Vec::new()
        };
        self.cards(vec![
            (t!("连接"), link),
            (t!("手机"), phones),
            (t!("其他电脑"), machines),
        ])
    }
    /// 其他电脑: each saved machine with 移除, then a field to add one. Looked at only
    /// for now (docs/multi-machine/spec.md, step 1).
    fn machine_rows(&self, cx: &Context<Self>) -> Vec<gpui::AnyElement> {
        let mut rows = Vec::new();
        for (index, spec) in self.machines.iter().enumerate() {
            let note = spec
                .path
                .clone()
                .unwrap_or_else(|| t!("自动找那台电脑上的 fibo").into());
            let remove = secondary(("machine-remove", index), t!("移除")).on_click(cx.listener(
                move |this, _, _, cx| {
                    let mut next = this.machines.clone();
                    next.remove(index);
                    this.save_machines(next, cx);
                },
            ));
            let control = div()
                .flex()
                .items_center()
                .gap(px(T::S8))
                .when(crate::machines::relay_paired(&spec.host), |d| {
                    d.child(self.route_picker(index, spec, cx))
                })
                .child(remove);
            rows.push(
                self.row(rows.is_empty(), &spec.host, &note, control)
                    .into_any_element(),
            );
        }
        let typed = self
            .remote_fields()
            .machine_field
            .read(cx)
            .text
            .trim()
            .to_owned();
        rows.push(
            self.row(
                rows.is_empty(),
                t!("加一台电脑"),
                self.machines_error.as_deref().unwrap_or(t!(
                    "填 ssh 能免密登录的主机名；那台电脑上要装着 Fibo。侧栏里只看，不能打字"
                )),
                div()
                    .flex()
                    .items_center()
                    .gap(px(T::S8))
                    .child(
                        div()
                            .w(px(T::FORM_WIDTH * 0.45))
                            .child(self.remote_fields().machine_field.clone()),
                    )
                    .child(
                        secondary("machine-add", t!("添加"))
                            .when(typed.is_empty(), |b| b.opacity(0.5))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let host = this
                                    .remote_fields()
                                    .machine_field
                                    .read(cx)
                                    .text
                                    .trim()
                                    .to_owned();
                                if host.is_empty() {
                                    return;
                                }
                                if this.machines.iter().any(|m| m.host == host) {
                                    this.machines_error = Some(t!("{host} 已经加过了", host));
                                    cx.notify();
                                    return;
                                }
                                let mut next = this.machines.clone();
                                next.push(crate::machines::Spec::new(host));
                                this.remote_fields()
                                    .machine_field
                                    .update(cx, |f, _| f.set_text(""));
                                this.save_machines(next, cx);
                            })),
                    ),
            )
            .into_any_element(),
        );
        rows
    }
    /// 路线 of a machine paired through the relay (docs/multi-machine/routes.md): both ways,
    /// the faster taken, or only one.
    fn route_picker(
        &self,
        index: usize,
        spec: &crate::machines::Spec,
        cx: &Context<Self>,
    ) -> gpui::Div {
        use crate::machines::Via;
        let chosen = (!spec.auto).then_some(spec.via);
        let choices = [
            (None, t!("自动")),
            (Some(Via::Ssh), t!("只走 ssh")),
            (Some(Via::Relay), t!("只走中继")),
        ];
        let mut picker = segments();
        for (i, (only, text)) in choices.into_iter().enumerate() {
            let host = spec.host.clone();
            picker = picker.child(
                segment(("machine-route", index * 3 + i), text, only == chosen).on_click(
                    cx.listener(move |this, _, _, cx| {
                        match crate::machines::set_route(&host, only) {
                            Ok(()) => {
                                this.machines = crate::machines::load().unwrap_or_default();
                                this.machines_error = None;
                                cx.emit(SettingsAction::MachinesChanged);
                            }
                            Err(e) => this.machines_error = Some(t!("没存上：{e}", e)),
                        }
                        cx.notify();
                    }),
                ),
            );
        }
        picker
    }
    fn save_machines(&mut self, next: Vec<crate::machines::Spec>, cx: &mut Context<Self>) {
        match crate::machines::save_keeping_quiet(&next) {
            Ok(()) => {
                self.machines = next;
                self.machines_error = None;
                cx.emit(SettingsAction::MachinesChanged);
            }
            Err(e) => self.machines_error = Some(t!("没存上：{e}", e)),
        }
        cx.notify();
    }
}

/// A state dot and its words, as 状态 and each relay's row show them.
fn status_dot(dot: gpui::Hsla, text: String) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(T::S6))
        .max_w(px(T::FORM_WIDTH * 0.6))
        .child(div().flex_none().size(px(T::DOT)).rounded_full().bg(dot))
        .child(label(text))
}
