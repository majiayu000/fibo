//! 设置 › 手机与远程: phones on a relay, the operation log, and other machines.
use super::*;
use fibo_core::protocol::RemoteState;

pub(super) struct RelayFields {
    address: Entity<Field>,
    key: Entity<Field>,
    backup_address: Entity<Field>,
    backup_key: Entity<Field>,
}

impl RelayFields {
    fn new(remote: &fibo_core::protocol::RemoteStatus, cx: &mut Context<SettingsView>) -> Self {
        let mut field = |name, saved, placeholder| {
            let field = cx.new(|cx| {
                Field::new(name, saved, cx)
                    .compact()
                    .placeholder(placeholder)
            });
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            field
        };
        let backup = remote.also.first().map_or("", String::as_str);
        Self {
            address: field(t!("中继地址"), &remote.relay, "https://relay.example.com"),
            key: field(t!("中继密钥"), "", t!("可不填")),
            backup_address: field(t!("备用中继"), backup, t!("可不填")),
            backup_key: field(t!("备用中继的密钥"), "", t!("可不填")),
        }
    }
}

impl SettingsView {
    fn relay_fields(&self) -> &RelayFields {
        self.relay_fields
            .as_ref()
            .expect("relay fields are initialized when the phone page is rendered")
    }

    /// The key as typed: None leaves the saved one.
    fn typed_key(&self, cx: &gpui::App) -> Option<String> {
        Some(self.relay_fields().key.read(cx).text.trim().to_owned()).filter(|k| !k.is_empty())
    }
    /// 备用中继 as typed and its key; the key empty keeps the saved one.
    fn typed_also(&self, cx: &gpui::App) -> (String, Option<String>) {
        let fields = self.relay_fields();
        let key = fields.backup_key.read(cx).text.trim().to_owned();
        let relay = fields.backup_address.read(cx).text.trim().to_owned();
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
                } else if r.moving.as_deref() == Some(&x.relay)
                    || r.moving_earlier.contains(&x.relay)
                {
                    let note = if r.devices_error.is_some() {
                        t!("{relay}：暂时无法核对设备是否已确认", relay = x.relay)
                    } else if r.moving_left > 0 {
                        t!(
                            "{relay}：还有 {n} 台设备未确认新地址，旧地址继续可用",
                            relay = x.relay,
                            n = r.moving_left
                        )
                    } else {
                        t!(
                            "{relay}：设备已确认新地址，下次保存或启动时移除旧地址",
                            relay = x.relay
                        )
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
        let fields = self.relay_fields();
        let relay = fields.address.read(cx).text.trim().to_owned();
        if enabled && relay.is_empty() {
            self.remote_error = Some(t!("先填中继地址"));
            cx.notify();
            return;
        }
        let key = self.typed_key(cx);
        let also = self.also_change(cx);
        for field in [&fields.key, &fields.backup_key] {
            field.update(cx, |f, cx| {
                f.set_text("");
                cx.notify();
            });
        }
        self.remote_error = None;
        cx.emit(SettingsAction::Remote {
            enabled,
            relay,
            key,
            also,
        });
    }
    pub(super) fn phones_page(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let r = &self.remote;
        self.relay_fields
            .get_or_insert_with(|| RelayFields::new(r, cx));
        let fields = self.relay_fields();
        let mut link = Vec::new();
        if self.shows(Page::Phones, t!("让手机连过来"), cx) {
            link.push(
                self.row(
                    true,
                    t!("让手机连过来"),
                    t!("这台电脑一直挂在中继上，配对过的手机在哪都能连过来；关掉后手机暂时连不上，配对还在。"),
                    self.switch("remote-on", r.enabled, cx).on_click(cx.listener(|this, _, _, cx| {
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
                    field(&fields.address),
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
                    field(&fields.key),
                )
                .into_any_element(),
            );
            link.push(
                self.row(
                    false,
                    t!("备用中继"),
                    t!("可不填。填了以后电脑同时挂在两台中继上，手机走先连通的那台，一台断了另一台照常；清空就去掉"),
                    field(&fields.backup_address),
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
                    field(&fields.backup_key),
                )
                .into_any_element(),
            );
            let typed = fields.address.read(cx).text.trim().to_owned();
            if typed != r.relay || self.typed_key(cx).is_some() || self.also_change(cx).is_some() {
                // A new main relay: the old one stays on until paired phones have moved.
                let moving = typed != r.relay && !r.relay.is_empty() && !r.devices.is_empty();
                link.push(
                    self.row(
                        false,
                        t!("改过的地址或密钥"),
                        if moving {
                            t!(
                                "保存后会重新连接，迁移期间旧中继仍可用。已配对的手机下次连上时会自动更新地址。通过旧中继配对的电脑须用新中继重新配对，连通后再撤销旧配对。"
                            )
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
        let mut devices = Vec::new();
        if self.shows(Page::Phones, t!("操作记录"), cx) {
            devices.push(
                self.row(
                    true,
                    t!("已配对设备"),
                    r.devices_error
                        .as_deref()
                        .unwrap_or_else(|| t!("在标题栏的手机按钮里配对手机或管理已配对设备")),
                    label(if r.devices_error.is_some() {
                        t!("配对状态未知").into()
                    } else {
                        t!("{len} 台设备", len = r.devices.len())
                    }),
                )
                .into_any_element(),
            );
            let title = t!("操作记录");
            devices.push(match self.runtime() {
                about::Runtime::Here(dir) => self.path_row(
                    false,
                    title,
                    dir.map(|r| r.join("remote-log.jsonl")),
                    cx,
                ),
                about::Runtime::There(host) => self.row(
                    false,
                    title,
                    &t!("操作记录保存在「{host}」上，本机无法直接打开。导出诊断包可查看最近的脱敏记录。", host),
                    secondary("export-remote-log", t!("导出诊断包")).on_click(
                        cx.listener(|_, _, _, cx| cx.emit(SettingsAction::ExportDiagnostics)),
                    ),
                ).into_any_element(),
            });
        }
        let machines = if self.shows(Page::Phones, t!("其他电脑"), cx) {
            self.machine_rows(cx)
        } else {
            Vec::new()
        };
        self.cards(vec![
            (t!("连接"), link),
            (t!("远程设备"), devices),
            (t!("其他电脑（本机）"), machines),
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
            let remove_host = spec.host.clone();
            let remove = secondary(("machine-remove", index), t!("移除")).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.save_machines(
                        |list| {
                            list.retain(|spec| spec.host != remove_host);
                            Ok(())
                        },
                        cx,
                    );
                },
            ));
            let relay = crate::machines::relay_paired(&spec.host);
            // Paired through the relay: one way until the user pairs the other (todo e86080e7).
            let (one_way, pair_back) = match relay {
                true => {
                    let (words, button) = self.pair_back_parts(index, &spec.host, cx);
                    (Some(words), button)
                }
                false => (None, None),
            };
            let control = div()
                .flex()
                .items_center()
                .gap(px(T::S8))
                .children(pair_back)
                .when(relay, |d| d.child(self.route_picker(index, spec, cx)))
                .child(remove);
            // Both ways and their round trips, where the way is chosen; the dot as beside
            // the name in the sidebar.
            let (tone, ways) = super::super::latency::both_ways(spec);
            let dot = tone.map_or_else(|| T::color(T::secondary()), Tone::dot);
            let under = [status_dot(dot, ways), label(note)]
                .into_iter()
                .chain(one_way.map(label))
                .collect::<Vec<_>>();
            rows.push(
                self.row_under(rows.is_empty(), &spec.host, under, control)
                    .into_any_element(),
            );
        }
        let typed = self.machine_field.read(cx).text.trim().to_owned();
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
                            .child(self.machine_field.clone()),
                    )
                    .child(
                        secondary("machine-add", t!("添加"))
                            .when(typed.is_empty(), |b| b.opacity(0.5))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let host = this.machine_field.read(cx).text.trim().to_owned();
                                if host.is_empty() {
                                    return;
                                }
                                if this.save_machines(
                                    |list| {
                                        if list.iter().any(|m| m.host == host) {
                                            return Err(std::io::Error::other(t!(
                                                "{host} 已经加过了",
                                                host
                                            )));
                                        }
                                        list.push(crate::machines::Spec::new(host));
                                        Ok(())
                                    },
                                    cx,
                                ) {
                                    this.machine_field.update(cx, |f, _| f.set_text(""));
                                }
                            })),
                    ),
            )
            .into_any_element(),
        );
        // Pairing over the relay is one way, and join writes only the relay
        // (docs/decisions/2026-11-27-computers-over-relay.md, docs/multi-machine/routes.md).
        rows.push(
            self.row(
                false,
                t!("经中继配对的电脑"),
                if self.machine_owner(cx).is_some() {
                    t!("在那台上运行 fibo remote pair --computer，再在这台上 join：只是这台能看那台。要那台也看这台，在它那一行点「也配反方向」。join 时会顺便试 ssh，连得上就两条路自动选快的")
                } else {
                    t!("请在本机窗口的「设置 › 手机与远程」里配反方向。")
                },
                div(),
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
                            Ok(list) => {
                                this.machines = list;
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
    fn save_machines(
        &mut self,
        change: impl FnOnce(&mut Vec<crate::machines::Spec>) -> std::io::Result<()>,
        cx: &mut Context<Self>,
    ) -> bool {
        let saved = match crate::machines::edit_list(change) {
            Ok(list) => {
                self.machines = list;
                self.machines_error = None;
                cx.emit(SettingsAction::MachinesChanged);
                true
            }
            Err(e) => {
                self.machines_error = Some(t!("没存上：{e}", e));
                false
            }
        };
        cx.notify();
        saved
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

#[cfg(all(test, debug_assertions, feature = "visual-test"))]
mod tests {
    use super::*;

    #[gpui::test]
    fn relay_settings_load_on_search_and_keep_the_draft(cx: &mut gpui::TestAppContext) {
        let (settings, cx) = cx.add_window_view(|_, cx| {
            SettingsView::new(Settings::default(), None, Default::default(), cx)
        });
        cx.run_until_parked();
        assert!(settings.read_with(cx, |view, _| view.relay_fields.is_none()));

        settings.update(cx, |view, cx| {
            view.remote.relay = "https://primary.example.com".into();
            view.remote.also = vec!["https://backup.example.com".into()];
            view.query.update(cx, |field, cx| {
                field.set_text("relay");
                cx.notify();
            });
        });
        cx.run_until_parked();
        settings.update(cx, |view, cx| {
            let fields = view.relay_fields();
            assert_eq!(fields.address.read(cx).text, "https://primary.example.com");
            assert_eq!(
                fields.backup_address.read(cx).text,
                "https://backup.example.com"
            );
            assert!(fields.key.read(cx).text.is_empty());
            assert!(fields.backup_key.read(cx).text.is_empty());
            fields
                .address
                .update(cx, |field, _| field.set_text("https://draft.example.com"));
            view.show_page(Page::General, cx);
        });
        cx.run_until_parked();
        settings.update(cx, |view, cx| view.show_page(Page::Phones, cx));
        cx.run_until_parked();
        assert_eq!(
            settings.read_with(cx, |view, cx| view
                .relay_fields()
                .address
                .read(cx)
                .text
                .clone()),
            "https://draft.example.com"
        );
    }
}
