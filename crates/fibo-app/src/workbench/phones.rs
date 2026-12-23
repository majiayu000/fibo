//! 手机: the title bar's phone button and its panel (direction B in the Keepline repo's
//! `specs/extensions/design/phone-pairing.html`). The button shows once phones are on or
//! paired: green with a count while any is connected, so a phone typing here is never
//! out of sight. The panel lists the paired phones, what each connected one watches and
//! last did, disconnects one, changes its role or unpairs it, and pairs a new one with a
//! QR code. The relay's address and key live on the settings page 「手机与远程」.
use super::*;
use fibo_core::protocol::{RemoteChange, RemoteDevice, RemotePhone, RemoteState, RemoteStatus};

const PANEL_WIDTH: f32 = 360.;
/// One QR module, and the light margin around the code that scanners need.
const QR_MODULE: f32 = 4.;
const QR_QUIET: usize = 3;
/// The phone outline: its size, corner, edge, and the dot on its corner while connected.
const GLYPH_WIDTH: f32 = 9.;
const GLYPH_HEIGHT: f32 = 13.;
const GLYPH_RADIUS: f32 = 2.;
const GLYPH_EDGE: f32 = 1.5;
const GLYPH_DOT: f32 = 6.;
const GLYPH_DOT_OUT: f32 = -4.;
const ROLES: [(&str, &str); 3] = [
    ("view", tk!("只看#role")),
    ("answer", tk!("能答审批")),
    ("full", tk!("完全控制")),
];

#[derive(Default)]
pub(super) struct Phones {
    pub(super) open: bool,
    /// The device whose role and unpair row is unfolded.
    more: Option<String>,
    pairing: Option<Pairing>,
    /// Why the last change was refused.
    note: Option<String>,
}

struct Pairing {
    name: Entity<Field>,
    role: &'static str,
    /// The link and its code, once the host paired the phone.
    link: Option<(String, Qr)>,
    /// The phone that link is for.
    device: String,
    busy: bool,
}

/// Dark modules, row by row.
struct Qr {
    width: usize,
    dark: Vec<bool>,
}

pub(super) fn role_label(role: &str) -> &'static str {
    ROLES
        .iter()
        .find(|(r, _)| *r == role)
        .map_or("", |(_, l)| fibo_core::i18n::say(l))
}

fn ago(ms_or_s: u64, millis: bool) -> String {
    let at = if millis { ms_or_s / 1000 } else { ms_or_s };
    crate::model::time::ago(at, crate::model::time::now())
}

fn act_label(op: &str) -> &'static str {
    match op {
        "keys" => t!("按了键"),
        "send" => t!("发了文字"),
        "answer" => t!("答了审批"),
        _ => t!("操作过"),
    }
}

/// A small phone outline; filled with a dot while connected.
fn phone_glyph(color: gpui::Hsla, live: bool) -> gpui::Div {
    div()
        .relative()
        .w(px(GLYPH_WIDTH))
        .h(px(GLYPH_HEIGHT))
        .flex_shrink_0()
        .rounded(px(GLYPH_RADIUS))
        .border(px(GLYPH_EDGE))
        .border_color(color)
        .when(live, |d| {
            d.child(
                div()
                    .absolute()
                    .right(px(GLYPH_DOT_OUT))
                    .top(px(GLYPH_DOT_OUT))
                    .size(px(GLYPH_DOT))
                    .rounded_full()
                    .bg(color),
            )
        })
}

pub(super) fn live_color() -> gpui::Hsla {
    Tone::Ok.dot()
}

/// The connection in a few words, with the color of its dot.
pub(super) fn state_line(r: &RemoteStatus) -> (gpui::Hsla, String) {
    let total = r.live.relays.len();
    let up = (r.live.relays.iter())
        .filter(|x| x.state == RemoteState::Connected)
        .count();
    match r.live.state {
        // Phones still get through, but a relay meant to stand in is down.
        RemoteState::Connected if up < total => {
            (Tone::Warn.dot(), t!("{up}/{total} 台中继已连上", up, total))
        }
        RemoteState::Connected => (live_color(), t!("中继已连上").into()),
        RemoteState::Connecting if r.live.detail.is_empty() => {
            (T::color(T::secondary()), t!("正在连中继…").into())
        }
        RemoteState::Connecting => (T::color(T::secondary()), r.live.detail.clone()),
        RemoteState::Failed => (
            Tone::Danger.dot(),
            t!("没连上：{detail}", detail = r.live.detail),
        ),
        RemoteState::Off => (T::color(T::muted()), t!("已关闭").into()),
    }
}

/// Under a pairing code: how long it works and what to do once someone else saw it, before
/// its phone first connects and after.
fn code_words(r: &RemoteStatus, device: &str) -> &'static str {
    let connected = r.live.online.iter().any(|p| p.device == device)
        || (r.devices.iter()).any(|d| d.id == device && d.last_seen.is_some());
    if connected {
        t!(
            "已配对。这个码仍然有效，直到取消这台手机的配对。被别人看到过，就点「完成」，在这台手机右边的 … 里取消配对，再重新配对。"
        )
    } else {
        t!(
            "请在 10 分钟内首次扫码，过期后重新配对。扫过以后这个码仍然有效，直到取消配对。只给这一台手机，别发给别人；被别人看到过，就取消配对再重新配对。"
        )
    }
}

impl Workbench {
    /// The title bar's phone button; absent until phones are on or one is paired.
    pub(super) fn phones_button(&self, cx: &Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        let r = &self.store.recognition().remote;
        if !r.enabled && r.devices.is_empty() && r.devices_error.is_none() {
            return None;
        }
        let online = r.live.online.len();
        let color = match r.live.state {
            RemoteState::Connected if online > 0 => live_color(),
            RemoteState::Failed => Tone::Danger.dot(),
            _ => T::color(T::secondary()),
        };
        let open = self.phones.open;
        Some(
            button("phones", "")
                .aria_label(if online > 0 {
                    t!("手机：{online} 台在线", online)
                } else {
                    t!("手机").into()
                })
                .gap(px(T::S6))
                .px(px(T::S8))
                .when(open, |d| d.bg(T::color(T::selection())))
                .child(phone_glyph(color, online > 0))
                .when(online > 0, |d| {
                    d.child(
                        div()
                            .font_features(T::tabular())
                            .text_color(color)
                            .child(online.to_string()),
                    )
                })
                .on_click(cx.listener(|this, _, _, cx| this.toggle_phones(cx))),
        )
    }

    /// Opens or closes the phones panel, from the title row's button or the sidebar's
    /// 连接手机.
    pub(super) fn toggle_phones(&mut self, cx: &mut Context<Self>) {
        if self.phones.open {
            self.close_phones(cx);
            return;
        }
        self.phones.open = true;
        self.phones.more = None;
        self.phones.note = None;
        cx.notify();
    }

    pub(super) fn close_phones(&mut self, cx: &mut Context<Self>) {
        self.cancel_phone_name(cx);
        self.phones = Phones::default();
        cx.notify();
    }

    fn cancel_phone_name(&mut self, cx: &mut Context<Self>) {
        if self
            .phones
            .pairing
            .take()
            .is_some_and(|form| form.link.is_none())
        {
            self.restore_shown_focus(cx);
        }
    }

    /// Sends a change to the host; a refusal shows in the panel.
    fn phones_request(
        &mut self,
        request: Request,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Reply, &mut Context<Self>) + 'static,
    ) {
        self.phones.note = None;
        let task = cx.background_spawn(self.store.send(request));
        cx.spawn(async move |this, cx| {
            let reply = task.await;
            let _ = this.update(cx, |this, cx| {
                let failed = match reply {
                    Ok(Reply::Error(e)) => Some(e),
                    Ok(reply) => {
                        done(this, reply, cx);
                        None
                    }
                    Err(e) => Some(e.to_string()),
                };
                if let Some(e) = failed {
                    this.phones.note = Some(e);
                    if let Some(p) = this.phones.pairing.as_mut() {
                        p.busy = false;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn change_device(&mut self, device: String, change: RemoteChange, cx: &mut Context<Self>) {
        self.phones.more = None;
        self.phones_request(Request::RemoteDevice { device, change }, cx, |_, _, _| ());
    }

    fn start_pairing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| {
            Field::new(t!("手机名字"), "", cx)
                .compact()
                .placeholder(t!("这台手机叫什么，比如 iPhone"))
        });
        cx.observe(&name, |this, _, cx| this.pane_changed(cx))
            .detach();
        window.focus(&name.focus_handle(cx), cx);
        self.phones.pairing = Some(Pairing {
            name,
            role: "full",
            link: None,
            device: String::new(),
            busy: false,
        });
        self.phones.more = None;
        cx.notify();
    }

    fn pair(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.phones.pairing.as_mut().filter(|p| !p.busy) else {
            return;
        };
        p.busy = true;
        let request = Request::RemotePair {
            name: p.name.read(cx).text.trim().to_owned(),
            role: p.role.to_owned(),
        };
        self.phones_request(request, cx, |this, reply, _| {
            let Some(p) = this.phones.pairing.as_mut() else {
                return;
            };
            p.busy = false;
            if let Reply::Text(link) = reply {
                p.device =
                    fibo_remote::link::Link::parse(&link).map_or(String::new(), |l| l.device);
                match qrcode::QrCode::new(link.as_bytes()) {
                    Ok(code) => {
                        let dark = code
                            .to_colors()
                            .into_iter()
                            .map(|c| c == qrcode::Color::Dark)
                            .collect();
                        p.link = Some((
                            link,
                            Qr {
                                width: code.width(),
                                dark,
                            },
                        ));
                    }
                    Err(e) => this.phones.note = Some(e.to_string()),
                }
            }
        });
    }

    /// A terminal as people know it: its tab's title.
    fn terminal_name(&self, terminal: &str) -> String {
        self.workspace
            .tabs
            .iter()
            .find(|t| {
                self.workspace
                    .tab_terminals(&t.id)
                    .iter()
                    .any(|id| id == terminal)
            })
            .map(|t| t.title.clone())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| terminal.chars().take(8).collect())
    }

    fn device_row(
        &self,
        d: &RemoteDevice,
        phone: Option<&RemotePhone>,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let color = if phone.is_some() {
            live_color()
        } else {
            T::color(T::secondary())
        };
        let detail = match phone {
            Some(p) => {
                let mut parts = vec![];
                if let Some(t) = p.watching.first() {
                    parts.push(t!("在看「{name}」", name = self.terminal_name(t)));
                } else {
                    parts.push(t!("在线").into());
                }
                if let Some(a) = &p.last {
                    parts.push(format!("{}{}", ago(a.at, true), act_label(&a.op)));
                }
                parts.join(" · ")
            }
            None => d.last_seen.map_or(t!("还没连过").into(), |at| {
                t!("{ago}连过", ago = ago(at, false))
            }),
        };
        let id = d.id.clone();
        let unfolded = self.phones.more.as_deref() == Some(d.id.as_str());
        let row = div()
            .flex()
            .items_center()
            .gap(px(T::S10))
            .px(px(T::S8))
            .py(px(T::S8))
            .rounded(px(T::CONTROL_RADIUS))
            .bg(T::color(T::raised()))
            .child(phone_glyph(color, phone.is_some()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(T::S2))
                    .child(
                        div()
                            .text_size(px(T::SMALL))
                            .text_color(T::color(T::primary()))
                            .child(match d.is_computer() {
                                true => t!("{name} · 电脑 · 完全控制", name = &d.name),
                                false => format!("{} · {}", d.name, role_label(&d.role)),
                            }),
                    )
                    .child(label(detail).truncate()),
            )
            .when(phone.is_some(), |r| {
                let id = id.clone();
                r.child(
                    button(format!("kick-{id}"), t!("断开#button"))
                        .h(px(T::PILL_HEIGHT))
                        .px(px(T::S8))
                        .border(px(T::BORDER_WIDTH))
                        .border_color(T::color(T::control()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change_device(id.clone(), RemoteChange::Kick, cx)
                        })),
                )
            })
            .child({
                let id = id.clone();
                button(format!("more-{id}"), "…")
                    .aria_label(t!("改权限或取消配对"))
                    .h(px(T::PILL_HEIGHT))
                    .px(px(T::S6))
                    .text_color(T::color(T::secondary()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.phones.more = if this.phones.more.as_ref() == Some(&id) {
                            None
                        } else {
                            Some(id.clone())
                        };
                        cx.notify();
                    }))
            });
        let mut block = div().flex().flex_col().gap(px(T::S4)).child(row);
        if phone.is_some_and(|p| p.twice) {
            block = block.child(
                label(t!(
                    "同一份配对正从两处同时在用。另一处不是你的话，取消配对再重新配对"
                ))
                .px(px(T::S8))
                .text_color(Tone::Warn.ink()),
            );
        }
        if unfolded {
            let mut roles = div().flex().items_center().gap(px(T::S4));
            // A computer has full control or nothing: less would only get it refused.
            if d.is_computer() {
                roles = roles.child(label(t!("电脑只能完全控制；不让它连就取消配对")));
            }
            for (role, text) in ROLES.into_iter().filter(|_| !d.is_computer()) {
                let on = d.role == role;
                let id = id.clone();
                roles = roles.child(
                    button(format!("role-{id}-{role}"), fibo_core::i18n::say(text))
                        .h(px(T::PILL_HEIGHT))
                        .px(px(T::S8))
                        .text_size(px(T::META))
                        .border(px(T::BORDER_WIDTH))
                        .border_color(T::color(if on { T::focus() } else { T::control() }))
                        .when(on, |b| b.bg(T::color(T::selection())))
                        .when(!on, |b| {
                            b.on_click(cx.listener(move |this, _, _, cx| {
                                this.change_device(id.clone(), RemoteChange::Role(role.into()), cx)
                            }))
                        }),
                );
            }
            block = block.child(
                label(t!(
                    "配对用的码在取消配对前一直有效。被别人看到过，就取消配对再重新配对"
                ))
                .px(px(T::S8)),
            );
            block = block.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(T::S8))
                    .child(roles)
                    .child(
                        button(format!("revoke-{id}"), t!("取消配对"))
                            .h(px(T::PILL_HEIGHT))
                            .px(px(T::S8))
                            .text_size(px(T::META))
                            .text_color(Tone::Danger.ink())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change_device(id.clone(), RemoteChange::Revoke, cx)
                            })),
                    ),
            );
        }
        block.into_any_element()
    }

    fn pairing_view(&self, p: &Pairing, cx: &Context<Self>) -> gpui::Div {
        if let Some((link, qr)) = &p.link {
            let side = (qr.width + QR_QUIET * 2) as f32 * QR_MODULE;
            let mut code = div()
                .w(px(side))
                .h(px(side))
                .p(px(QR_QUIET as f32 * QR_MODULE))
                .bg(gpui::white())
                .rounded(px(T::CONTROL_RADIUS))
                .flex()
                .flex_col();
            // Runs of dark modules, so a row is a few boxes rather than one per module.
            for row in qr.dark.chunks(qr.width) {
                let mut line = div().h(px(QR_MODULE)).flex();
                let mut x = 0;
                while x < row.len() {
                    let run = row[x..].iter().take_while(|&&d| d == row[x]).count();
                    line = line.child(
                        div()
                            .w(px(run as f32 * QR_MODULE))
                            .h_full()
                            .when(row[x], |d| d.bg(gpui::black())),
                    );
                    x += run;
                }
                code = code.child(line);
            }
            let link = link.clone();
            return div()
                .flex()
                .flex_col()
                .gap(px(T::S10))
                .child(div().flex().justify_center().child(code))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(T::S4))
                        .text_size(px(T::SMALL))
                        .child(t!(
                            "用 Fibo 手机 App 扫这个码：「{name}」 · {role}",
                            name = p.name.read(cx).text.trim(),
                            role = role_label(p.role)
                        ))
                        .child(label(code_words(
                            &self.store.recognition().remote,
                            &p.device,
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(
                            button("copy-link", self.copy_label("copy-link", t!("复制链接")))
                                .border(px(T::BORDER_WIDTH))
                                .border_color(T::color(T::control()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy_text("copy-link", link.clone(), cx)
                                })),
                        )
                        .child(button("pair-done", t!("完成")).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.phones.pairing = None;
                                cx.notify();
                            },
                        ))),
                );
        }
        let mut roles = div().flex().items_center().gap(px(T::S4));
        for (role, text) in ROLES {
            let on = p.role == role;
            roles = roles.child(
                button(format!("pair-role-{role}"), fibo_core::i18n::say(text))
                    .h(px(T::PILL_HEIGHT))
                    .px(px(T::S8))
                    .text_size(px(T::META))
                    .border(px(T::BORDER_WIDTH))
                    .border_color(T::color(if on { T::focus() } else { T::control() }))
                    .when(on, |b| b.bg(T::color(T::selection())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(p) = this.phones.pairing.as_mut() {
                            p.role = role;
                        }
                        cx.notify();
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(T::S10))
            .child(div().text_size(px(T::SMALL)).child(t!("配对新手机")))
            .child(p.name.clone())
            .child(roles)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(button("pair-cancel", t!("取消")).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.cancel_phone_name(cx);
                            cx.notify();
                        },
                    )))
                    .child(
                        button(
                            "pair-go",
                            if p.busy {
                                t!("正在生成…")
                            } else {
                                t!("生成二维码")
                            },
                        )
                        .bg(T::color(T::accent()))
                        .text_color(T::color(T::on_accent()))
                        .on_click(cx.listener(|this, _, _, cx| this.pair(cx))),
                    ),
            )
    }

    /// The panel under the phone button; a click outside closes it.
    pub(super) fn phones_panel(&self, window: &Window, cx: &Context<Self>) -> gpui::AnyElement {
        let r = &self.store.recognition().remote;
        let (dot, state) = state_line(r);
        let mut body = div().flex().flex_col().gap(px(T::S8));
        if let Some(p) = &self.phones.pairing {
            body = body.child(self.pairing_view(p, cx));
        } else {
            if let Some(error) = &r.devices_error {
                body = body.child(label(error.clone()));
            } else if r.devices.is_empty() {
                body = body.child(label(t!("还没有配对的手机")));
            }
            for d in &r.devices {
                let phone = r.live.online.iter().find(|p| p.device == d.id);
                body = body.child(self.device_row(d, phone, cx));
            }
            let can_pair = !r.relay.is_empty();
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt(px(T::S4))
                    .child(
                        button("pair-new", t!("配对新手机…"))
                            .when(can_pair, |b| {
                                b.bg(T::color(T::accent()))
                                    .text_color(T::color(T::on_accent()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.start_pairing(window, cx)
                                    }))
                            })
                            .when(!can_pair, |b| b.opacity(T::DISABLED_OPACITY)),
                    )
                    .child(
                        button("phones-settings", t!("设置 › 手机与远程"))
                            .text_color(T::color(T::secondary()))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_phones(cx);
                                this.show_settings_page(settings::Page::Phones, window, cx);
                            })),
                    ),
            );
            if !can_pair {
                body = body.child(label(t!("先在 设置 › 手机与远程 里填中继地址")));
            }
        }
        if let Some(note) = &self.phones.note {
            body = body.child(label(note.clone()).text_color(Tone::Danger.ink()));
        }
        let viewport = window.viewport_size();
        gpui::deferred(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.close_phones(cx)),
                )
                .child(
                    div()
                        .id("phones-panel")
                        .absolute()
                        .top(px(T::TOP))
                        .left((viewport.width - px(PANEL_WIDTH + T::S8)).max(px(0.)))
                        .w(px(PANEL_WIDTH))
                        .p(px(T::S10))
                        .flex()
                        .flex_col()
                        .gap(px(T::S10))
                        .bg(T::color(T::popover()))
                        .border(px(T::BORDER_WIDTH))
                        .border_color(T::color(T::control()))
                        .rounded(px(T::POPOVER_RADIUS))
                        .shadow_lg()
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(T::SMALL))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(t!("手机")),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(T::S6))
                                        .min_w_0()
                                        .child(div().size(px(T::DOT)).rounded_full().bg(dot))
                                        .child(label(state).truncate()),
                                ),
                        )
                        .child(body),
                ),
        )
        .with_priority(2)
        .into_any_element()
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub(crate) fn visual_remote(&self) -> RemoteStatus {
        self.store.recognition().remote.clone()
    }
    pub(crate) fn visual_phones(
        &mut self,
        open: bool,
        more: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.settings = None;
        self.phones = Phones {
            open,
            more,
            ..Default::default()
        };
        cx.notify();
    }
    pub(crate) fn visual_focus_phone_name(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Field> {
        self.phones.open = true;
        self.start_pairing(window, cx);
        let name = self.phones.pairing.as_ref().unwrap().name.clone();
        name.update(cx, |field, cx| {
            field.set_text("Test phone");
            cx.notify();
        });
        name
    }

    pub(crate) fn visual_phones_pair(
        &mut self,
        name: &str,
        role: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.phones.open = true;
        self.start_pairing(window, cx);
        if let Some(p) = self.phones.pairing.as_mut() {
            p.role = role;
            p.name.update(cx, |f, cx| {
                f.set_text(name);
                cx.notify();
            });
        }
        self.pair(cx);
    }
    pub(crate) fn visual_phones_link(&self) -> Option<String> {
        let link = self.phones.pairing.as_ref()?.link.as_ref()?;
        Some(link.0.clone())
    }
    pub(crate) fn visual_phones_kick(&mut self, device: &str, cx: &mut Context<Self>) {
        self.change_device(device.into(), RemoteChange::Kick, cx);
    }
    pub(crate) fn visual_phones_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_phones(cx);
        self.show_settings_page(settings::Page::Phones, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pairing_code_is_said_to_keep_working_before_and_after_its_phone_connects() {
        let mut r: RemoteStatus = serde_json::from_value(serde_json::json!({
            "enabled": true, "relay": "https://relay.example", "state": "Connected",
            "devices": [{"id": "new", "name": "a", "role": "full", "paired": 1, "last_seen": null},
                        {"id": "other", "name": "b", "role": "full", "paired": 1, "last_seen": 2}],
        }))
        .unwrap();
        let before = code_words(&r, "new");
        assert!(
            before.contains("10 分钟") && before.contains("仍然有效，直到取消配对"),
            "{before}"
        );
        r.devices[0].last_seen = Some(3);
        let after = code_words(&r, "new");
        assert!(
            after.starts_with("已配对") && after.contains("直到取消这台手机的配对"),
            "{after}"
        );
    }
}
