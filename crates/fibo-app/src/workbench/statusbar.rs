//! The window's bottom edge: this machine and how many sessions it lists on the left, the
//! usage limits, diagnostics and settings on the right. The limits get one cell per CLI,
//! each with its 5h and week windows and a thin bar. Only pinned providers appear in
//! the bar, as space allows; the popover lists them and every available reading.
use super::statusbar_update::divider;
use super::*;
use crate::ui::widgets::gauge;
use fibo_core::agent::Agent;
use fibo_core::quota::{NEAR, OVER, Quota, Window as QuotaWindow};

mod awake;
mod sessions;

/// Which of the bar's popovers is open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum StatusPop {
    Sessions,
    Quota,
}

impl Workbench {
    pub(super) fn statusbar_view(
        &self,
        width: f32,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let fit = Fit::of(width);
        let open = self.statusbar;
        let cut = self.store.cut_off();
        let degraded = self.store.host_degraded();
        let pressure = if self.host.attached() {
            None
        } else {
            super::pressure::tight(cx)
        };
        let detail = (self.store.cut_off_reason())
            .unwrap_or(&self.store.recognition().detail)
            .to_owned();
        // 「本机 · 11 个没收尾」: this machine and what is not wrapped up there, the number
        // the board's heading and the sidebar's foot say too (#520). What needs you is the
        // title row's 要你处理 alone; a click here still lists what works or waits.
        let unfinished = self.facts().unfinished;
        let home = self.home_button(cx);
        let host = item("status-host", open == Some(StatusPop::Sessions))
            .when(home.is_none(), |button| {
                button.track_focus(&self.regions.status.first)
            })
            .aria_label(t!(
                "{name}，{unfinished} 个没收尾",
                name = self.host.name(),
                unfinished
            ))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_status(StatusPop::Sessions, cx)))
            .child(div().size(px(T::DOT)).rounded_full().bg(if cut {
                Tone::Danger.dot()
            } else if degraded {
                Tone::Warn.dot()
            } else {
                Tone::Ok.dot()
            }))
            // A cut connection always says so; a healthy one can go down to its dot.
            .when(cut || fit.host_label, |d| {
                d.child(
                    div()
                        .text_color(if cut {
                            Tone::Danger.ink()
                        } else {
                            T::color(T::secondary())
                        })
                        .child(if cut {
                            Self::cut_off_words(self.gave_up_reconnecting())
                                .1
                                .to_owned()
                        } else if fit.working {
                            t!(
                                "{name} · {unfinished} 个没收尾",
                                name = self.host.name(),
                                unfinished
                            )
                        } else {
                            self.host.name()
                        }),
                )
            })
            // Another machine's host: the round trip typing there waits for.
            .when(self.host.attached() && !cut, |d| {
                d.children(
                    super::latency::latency_tag(&self.host.name())
                        .map(|tag| div().flex().gap(px(T::S4)).child("·").child(tag)),
                )
            })
            .tooltip(super::diagnostics::tip(vec![
                if cut {
                    t!("和后台 Fibo 的连接断了，侧栏和鸟瞰停在断开那一刻").into()
                } else if degraded {
                    t!("后台仍在运行，部分功能异常。请查看窗口上方的提示。").into()
                } else {
                    t!("后台 Fibo 在运行，按事件更新，不定时轮询").into()
                },
                detail,
            ]));
        div()
            .id("statusbar")
            .map(|bar| self.regions.status.bar(bar))
            .h(px(T::STATUSBAR))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(T::S2))
            .px(px(T::S6))
            .border_t(px(T::BORDER_WIDTH))
            .border_color(T::color(T::border()))
            .bg(T::surface(T::panel()))
            .text_size(px(T::CHIP_SIZE))
            .font_features(T::tabular())
            .whitespace_nowrap()
            .children(home.map(|button| {
                button
                    .track_focus(&self.regions.status.first)
                    .focus_visible(super::render::session_keys::focus_ring)
            }))
            .child(host)
            .child(div().flex_1())
            .children(self.awake_item(fit.working, cx))
            .children(self.update_item(cx))
            .children(fit.working.then(|| self.hook_item(cx)).flatten())
            .child(self.quota_cells(cx))
            // The OS reports pressure for this Mac. A click opens its memory diagnostics.
            .when_some(pressure, |d, (pressure, swap)| {
                let tone = if pressure == fibo_core::diagnostics::Pressure::Critical {
                    Tone::Danger
                } else {
                    Tone::Warn
                };
                d.child(divider()).child(
                    item("status-memory", false)
                        .aria_label(t!("内存{label}", label = pressure.label()))
                        .gap(px(T::S4))
                        .child(div().size(px(T::DOT)).rounded_full().bg(tone.dot()))
                        .child(
                            div()
                                .text_color(tone.ink())
                                .child(t!("内存{label}", label = pressure.label())),
                        )
                        .when(swap > 0 && fit.working, |d| {
                            d.child(
                                div()
                                    .text_color(T::color(T::secondary()))
                                    .child(t!("交换 {v1}", v1 = fibo_core::diagnostics::gib(swap))),
                            )
                        })
                        .tooltip(super::diagnostics::tip(vec![
                            t!("系统内存压力{label}", label = pressure.label()),
                            t!("点开本机诊断，看谁占得多").into(),
                        ]))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.show_diagnostics(window, cx)),
                        ),
                )
            })
            // A run closed mid-way shows here even when the bar is too narrow for the entry.
            .when(
                fit.diagnose || fit.settings || self.diagnostics_away.is_some(),
                |d| d.child(divider()),
            )
            .when(fit.diagnose || self.diagnostics_away.is_some(), |d| {
                d.child(self.diagnose_item(cx))
            })
            // 设置 is at the sidebar's foot; the bar ends on the palette, as in the v3 design.
            .when(fit.settings, |d| {
                d.child(
                    item("open-palette", false)
                        .aria_label(t!("命令面板"))
                        .gap(px(T::S4))
                        .child(
                            div()
                                .text_color(T::color(T::muted()))
                                .child(crate::keymap::keycap(cx, crate::keymap::Action::Search)),
                        )
                        .child(t!("命令"))
                        .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx))),
                )
            })
    }

    pub(super) fn toggle_status(&mut self, pop: StatusPop, cx: &mut Context<Self>) {
        self.statusbar = if self.statusbar == Some(pop) {
            None
        } else {
            Some(pop)
        };
        cx.notify();
    }

    /// The sessions the sidebar would show: working ones and those that need you.
    fn status_sessions(&self) -> (Vec<&AgentSession>, Vec<&AgentSession>) {
        let needs = self.needs_you();
        let working = self
            .workspace
            .agent_sessions
            .iter()
            .map(|s| &**s)
            .filter(|s| {
                s.current
                    && self.session_hidden(s).is_none()
                    && !self.session_closed(s)
                    && status_of(&self.workspace, s).moving()
                    && !needs.iter().any(|n| n.id == s.id)
            })
            .collect();
        (working, needs)
    }

    fn quota_cells(&self, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        let pins = cx.global::<QuotaPins>();
        let on = self.statusbar == Some(StatusPop::Quota);
        let b = item("status-quota", on)
            .min_w_0()
            .gap(px(T::S10))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_status(StatusPop::Quota, cx)));
        if pins.0.is_empty() {
            return b
                .aria_label(t!("额度"))
                .child(div().text_color(T::color(T::muted())).child(t!("额度")))
                .child(caret());
        }
        let now = now();
        let all = super::redraw::quotas(&self.workspace, now, &self.host);
        // Lay out whole cells in the space left by the other controls. Keep the
        // opener outside the clipped row so folded providers are always reachable.
        let row_height = px(T::STATUSBAR - T::S6);
        let mut row = div()
            .min_w_0()
            .h(row_height)
            .overflow_hidden()
            .flex()
            .flex_wrap()
            .content_start()
            .gap(px(T::S10));
        let mut said = Vec::new();
        for (agent, quota) in pins.readings(&all) {
            let name = self.host.agent_name(agent);
            let stale = quota.is_some_and(|q| q.stale(now));
            let mut cell = div()
                .flex()
                .items_center()
                .gap(px(T::S4))
                .px(px(T::S4))
                .rounded(px(T::CHIP_RADIUS))
                .bg(T::color(T::chip()))
                .child(super::board::named_mark(
                    agent,
                    &name,
                    T::color(T::secondary()),
                ))
                .when(stale, |d| {
                    d.child(div().text_color(T::color(T::muted())).child("*"))
                });
            let slot = div().flex_shrink_0().flex().items_center().h(row_height);
            let Some(quota) = quota else {
                let waiting = t!("{name} · 等待新读数", name);
                said.push(waiting.clone());
                row = row.child(slot.child(cell.child(label(waiting))));
                continue;
            };
            let windows: Vec<_> = (quota.windows.iter())
                .filter(|w| !w.reset(now) && w.on_bar())
                .collect();
            if windows.is_empty() {
                cell = cell.child(div().text_color(T::color(T::muted())).child(
                    if quota.error.is_empty() {
                        t!("已重置")
                    } else {
                        t!("等待读数")
                    },
                ));
            }
            for (i, w) in windows.iter().enumerate() {
                let (fill, ink) = colors(w, stale);
                said.push(format!("{name} {} {}%", w.label(), w.used));
                cell = cell
                    .when(i > 0, |d| {
                        d.child(div().text_color(T::color(T::muted())).child("·"))
                    })
                    .child(div().text_color(T::color(T::muted())).child(w.label()))
                    .child(thin_bar(share(w), fill))
                    .child(
                        div()
                            .text_color(ink)
                            .when(w.used >= NEAR && !stale, |d| {
                                d.font_weight(gpui::FontWeight::SEMIBOLD)
                            })
                            .child(format!("{}%", w.used)),
                    );
            }
            row = row.child(slot.child(cell));
        }
        b.aria_label(t!("额度：{v1}", v1 = said.join(t!("，"))))
            .child(row)
            .child(caret())
    }

    /// The open popover over the bar; a click outside closes it.
    pub(super) fn statusbar_popover(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let pop = self.statusbar?;
        let panel = div()
            .id("status-popover")
            .absolute()
            .bottom(px(T::STATUSBAR + T::S4))
            .p(px(T::S12))
            .flex()
            .flex_col()
            .gap(px(T::S6))
            .bg(T::color(T::popover()))
            .border(px(T::BORDER_WIDTH))
            .border_color(T::color(T::control()))
            .rounded(px(T::CONTROL_RADIUS))
            .shadow_lg()
            .text_size(px(T::SMALL))
            .font_features(T::tabular())
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let panel = match pop {
            StatusPop::Quota => self.quota_popover(
                panel
                    .right(px(T::S6))
                    .w(px(T::STATUS_POP))
                    .max_h(gpui::relative(0.85))
                    .overflow_y_scroll(),
                cx,
            ),
            StatusPop::Sessions => {
                self.sessions_popover(panel.left(px(T::S6)).w(px(T::STATUS_POP)), cx)
            }
        };
        Some(
            gpui::deferred(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.statusbar = None;
                            cx.notify();
                        }),
                    )
                    .child(panel),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    fn quota_popover(
        &self,
        mut panel: gpui::Stateful<gpui::Div>,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let now = now();
        let all = super::redraw::quotas(&self.workspace, now, &self.host);
        let pins = cx.global::<QuotaPins>();
        let mut readings: Vec<_> = all.iter().map(|(a, q)| (*a, Some(q))).collect();
        readings.sort_by_key(|(_, q)| {
            std::cmp::Reverse(q.and_then(|q| q.tightest(now)).map_or(0, |w| w.used))
        });
        readings.extend(pins.readings(&all).filter(|(_, q)| q.is_none()));
        panel = panel.child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(t!("额度")),
        );
        if readings.is_empty() {
            panel = panel.child(label(t!("这一周用过的 Agent 都还没留下额度记录")));
        }
        let named = all
            .iter()
            .any(|(_, q)| q.windows.iter().any(|w| !w.name.is_empty()));
        for (agent, quota) in readings {
            let name = self.host.agent_name(agent);
            let stale = quota.is_some_and(|q| q.stale(now));
            let pinned = pins.0.contains(&agent);
            let mut head = div().flex().items_baseline().gap(px(T::S6)).child(
                div().font_weight(gpui::FontWeight::SEMIBOLD).child(format!(
                    "{}{}",
                    name,
                    if stale { " *" } else { "" }
                )),
            );
            if let Some(quota) = quota.filter(|q| !q.plan.is_empty()) {
                head = head.child(label(quota.plan.clone()));
            }
            head = head
                .when(pinned, |d| {
                    d.child(
                        label(t!("已固定"))
                            .px(px(T::S4))
                            .rounded(px(T::CHIP_RADIUS))
                            .bg(T::color(T::selection())),
                    )
                })
                .child(div().flex_1())
                .when_some(quota.filter(|q| q.at != 0), |d, q| {
                    d.child(label(t!("读数 {v1}", v1 = ago(q.at, now))))
                })
                .child(Self::pin_chip(agent, &name, pinned));
            let mut block = div()
                .flex()
                .flex_col()
                .gap(px(T::S4))
                .py(px(T::S4))
                .when(pinned, |d| {
                    d.px(px(T::S4))
                        .rounded(px(T::CHIP_RADIUS))
                        .bg(T::color(T::chip()))
                })
                .child(head);
            let Some(quota) = quota else {
                panel = panel.child(block.child(label(t!("等待新读数"))));
                continue;
            };
            if !quota.error.is_empty() {
                block = block.child(label(quota.error.clone()));
            }
            let label_w = T::S20 + if named { T::S20 + T::S20 } else { T::S10 };
            for w in &quota.windows {
                let (fill, ink) = colors(w, stale);
                let reset = w.reset(now);
                block = block.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(T::S8))
                        .text_size(px(T::CHIP_SIZE))
                        .child(
                            div()
                                .w(px(label_w))
                                .text_color(T::color(T::muted()))
                                .child(w.label()),
                        )
                        .child(div().w(px(T::STATUS_POP_GAUGE)).child(gauge(
                            if reset { 0. } else { share(w) },
                            fill,
                            T::METER + 2.,
                        )))
                        .child(
                            div()
                                .w(px(T::S20 + T::S20))
                                .flex()
                                .justify_end()
                                .text_color(ink)
                                .child(if reset {
                                    t!("已重置").into()
                                } else {
                                    format!("{}%", w.used)
                                }),
                        )
                        .child(div().flex_1())
                        .child(label(if reset {
                            t!("等待新读数").into()
                        } else if w.resets_at == 0 {
                            String::new()
                        } else if let Some(spare) = w.spare(now) {
                            t!(
                                "{v1} 后重置 · 还有 {spare}% 没用",
                                v1 = left(w.resets_at, now),
                                spare
                            )
                        } else {
                            t!(
                                "{v1} 后 · {v2} 重置",
                                v1 = left(w.resets_at, now),
                                v2 = upcoming(w.resets_at, now)
                            )
                        })),
                );
            }
            panel = panel.child(
                block
                    .border_t(px(T::BORDER_WIDTH))
                    .border_color(T::color(T::border())),
            );
        }
        panel.child(
            label(t!(
                "读各家本机记录和插件采集的额度。* 表示读数过期或刷新失败"
            ))
            .pt(px(T::S4))
            .border_t(px(T::BORDER_WIDTH))
            .border_color(T::color(T::border())),
        )
    }

    fn pin_chip(agent: Agent, name: &str, pinned: bool) -> gpui::Stateful<gpui::Div> {
        let text = if pinned {
            t!("取消固定")
        } else {
            t!("固定到状态栏")
        };
        let action = if pinned {
            t!("从状态栏取消固定 {name}", name)
        } else {
            t!("状态栏固定显示 {name}", name)
        };
        div()
            .id(gpui::SharedString::from(format!(
                "quota-pin-{}",
                agent.key()
            )))
            .role(gpui::accesskit::Role::Button)
            .aria_label(action.clone())
            .tooltip(super::diagnostics::tip(vec![action]))
            .px(px(T::S6))
            .rounded(px(T::CHIP_RADIUS))
            .text_size(px(T::CHIP_SIZE))
            .cursor_pointer()
            .border(px(T::BORDER_WIDTH))
            .border_color(T::color(T::border()))
            .text_color(T::color(T::secondary()))
            .hover(|s| {
                s.bg(T::color(T::button_hover()))
                    .text_color(T::color(T::primary()))
            })
            .child(text)
            .on_click(move |_, _, cx| {
                cx.update_global::<QuotaPins, _>(|pins, _| {
                    pins.toggle(agent);
                    pins.save();
                });
            })
    }

    /// The pane header's warning when the CLI running there has used up a window.
    pub(super) fn quota_alert(&self, session: &AgentSession) -> Option<String> {
        let now = now();
        let all = super::redraw::quotas(&self.workspace, now, &self.host);
        let (_, quota) = all.iter().find(|(a, _)| *a == session.runtime)?;
        let w = quota
            .windows
            .iter()
            .filter(|w| !w.reset(now) && w.used >= OVER)
            .max_by_key(|w| w.used)?;
        Some(if w.resets_at > now {
            t!(
                "{name} {label}额度已用 {used}%，{v4}后重置",
                name = self.host.agent_name(session.runtime),
                label = w.label(),
                used = w.used,
                v4 = left(w.resets_at, now)
            )
        } else {
            t!(
                "{name} {label}额度已用 {used}%",
                name = self.host.agent_name(session.runtime),
                label = w.label(),
                used = w.used
            )
        })
    }
}

#[derive(Default)]
pub(super) struct QuotaPins(Vec<Agent>);

impl gpui::Global for QuotaPins {}

impl QuotaPins {
    fn path() -> Option<std::path::PathBuf> {
        crate::ui::status_colors::config_dir().map(|d| d.join("quota-pin"))
    }

    pub(super) fn load() -> Self {
        Self::path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map_or_else(Self::default, |text| Self::parse(&text))
    }

    fn parse(text: &str) -> Self {
        Self(
            text.lines()
                .map(str::trim)
                .filter(|key| !key.is_empty())
                .map(Agent::from_key)
                .collect(),
        )
    }

    fn toggle(&mut self, agent: Agent) {
        if let Some(index) = self.0.iter().position(|a| *a == agent) {
            self.0.remove(index);
        } else {
            self.0.push(agent);
        }
    }

    fn readings<'a>(
        &'a self,
        all: &'a [(Agent, Quota)],
    ) -> impl Iterator<Item = (Agent, Option<&'a Quota>)> {
        self.0
            .iter()
            .map(|&agent| (agent, all.iter().find(|(a, _)| *a == agent).map(|(_, q)| q)))
    }

    fn text(&self) -> String {
        self.0
            .iter()
            .map(|agent| agent.key())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Best effort: if writing fails the choices still hold until quit.
    fn save(&self) {
        let Some(path) = Self::path() else { return };
        let _ = path.parent().map(std::fs::create_dir_all);
        let _ = fibo_platform::fs::write_atomic(&path, self.text().as_bytes());
    }
}

/// A quota cell's bar: a thin track, filled to the share used.
fn thin_bar(share: f64, fill: gpui::Hsla) -> gpui::Div {
    div()
        .w(px(T::STATUS_GAUGE))
        .h(px(T::METER))
        .flex_shrink_0()
        .rounded_full()
        .overflow_hidden()
        .bg(T::color(T::control()))
        .child(
            div()
                .h_full()
                .w(gpui::relative(share as f32))
                .rounded_full()
                .bg(fill),
        )
}

fn share(w: &QuotaWindow) -> f64 {
    f64::from(w.used.min(100)) / 100.
}

/// The bar's fill and the number's ink: green, orange from 80%, red from 95%; gray once stale.
fn colors(w: &QuotaWindow, stale: bool) -> (gpui::Hsla, gpui::Hsla) {
    match w.level() {
        _ if stale => (T::color(T::muted()), T::color(T::muted())),
        "high" => (Tone::Danger.dot(), Tone::Danger.ink()),
        "mid" => (Tone::Warn.dot(), Tone::Warn.ink()),
        _ => (Tone::Ok.dot(), T::color(T::body())),
    }
}

/// Time left as the bar has room for: `2天4小时`, `4小时20分`, `12分` (`2d4h` in English).
pub(super) fn left(at: u64, now: u64) -> String {
    let s = at.saturating_sub(now);
    let (d, h, m) = (s / 86_400, s % 86_400 / 3600, s % 3600 / 60);
    if d > 0 {
        t!("{d}天{h}小时", d, h)
    } else if h > 0 {
        t!("{h}小时{m}分", h, m)
    } else {
        t!("{m}分", m = m.max(1))
    }
}

/// One clickable spot on the bar, filled while its popover is open.
/// What fits in the status bar at a window width. Things give way from the right: 本机诊断
/// first, then ⌘P 命令, the word 后台 and the running count; the dot, 等你 and the quota button
/// stay at every width (quota-meter/statusbar.html).
#[derive(Debug, PartialEq, Eq)]
struct Fit {
    diagnose: bool,
    settings: bool,
    host_label: bool,
    working: bool,
}
/// Below this, 本机诊断 goes (it is also in ⌘P and the app menu).
const FIT_DIAGNOSE: f32 = 820.;
/// Below this, only the dot, 等你 and the quota button stay (⌘P still opens the palette).
const FIT_MINIMAL: f32 = 640.;
impl Fit {
    fn of(width: f32) -> Self {
        let roomy = width >= FIT_MINIMAL;
        Fit {
            diagnose: width >= FIT_DIAGNOSE,
            settings: roomy,
            host_label: roomy,
            working: roomy,
        }
    }
}

pub(super) fn item(id: &'static str, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .tab_index(0)
        .focus_visible(super::render::session_keys::focus_ring)
        .role(gpui::accesskit::Role::Button)
        .h(px(T::STATUSBAR - T::S6))
        .px(px(T::S8))
        .flex()
        .items_center()
        .gap(px(T::S6))
        .rounded(px(T::CHIP_RADIUS))
        .text_color(T::color(T::secondary()))
        .cursor_pointer()
        .hover(|s| s.bg(T::color(T::button_hover())))
        .when(on, |d| {
            d.bg(T::color(T::selection()))
                .text_color(T::color(T::primary()))
        })
}

fn caret() -> gpui::Div {
    div()
        .flex_shrink_0()
        .text_size(px(T::S8))
        .text_color(T::color(T::muted()))
        .child("▲")
}

#[cfg(test)]
mod tests {
    use super::{QuotaPins, left};
    use fibo_core::agent::Agent;
    use fibo_core::quota::Quota;

    #[test]
    fn quota_pins_are_independent_and_do_not_fill_from_other_readings() {
        let q = Quota {
            error: String::new(),
            at: 0,
            plan: String::new(),
            windows: Vec::new(),
        };
        let all = [
            (Agent::Grok, q.clone()),
            (Agent::Claude, q.clone()),
            (Agent::Codex, q),
        ];
        let mut pins = QuotaPins::parse("Claude\n");
        pins.toggle(Agent::Grok);
        pins.toggle(Agent::Codex);
        assert_eq!(
            pins.readings(&all).map(|(a, _)| a).collect::<Vec<_>>(),
            [Agent::Claude, Agent::Grok, Agent::Codex]
        );
        pins.toggle(Agent::Grok);
        let mut pins = QuotaPins::parse(&pins.text());
        assert_eq!(
            pins.readings(&all[..2]).collect::<Vec<_>>(),
            [(Agent::Claude, Some(&all[1].1)), (Agent::Codex, None)]
        );
        pins.toggle(Agent::Claude);
        pins.toggle(Agent::Codex);
        assert_eq!(QuotaPins::parse(&pins.text()).readings(&all).count(), 0);
    }

    #[test]
    fn time_left_fits_the_bar() {
        assert_eq!(left(1000 + 2 * 86_400 + 4 * 3600 + 59, 1000), "2天4小时");
        assert_eq!(left(1000 + 4 * 3600 + 20 * 60, 1000), "4小时20分");
        assert_eq!(left(1000 + 30, 1000), "1分");
        assert_eq!(left(500, 1000), "1分");
    }
}

#[cfg(test)]
mod fit_tests {
    use super::*;

    #[test]
    fn things_give_way_from_the_right_as_the_window_narrows() {
        let all = Fit {
            diagnose: true,
            settings: true,
            host_label: true,
            working: true,
        };
        assert_eq!(Fit::of(1440.), all);
        assert_eq!(Fit::of(820.), all);
        assert_eq!(
            Fit::of(819.),
            Fit {
                diagnose: false,
                ..all
            }
        );
        assert_eq!(
            Fit::of(639.),
            Fit {
                diagnose: false,
                settings: false,
                host_label: false,
                working: false
            }
        );
    }
}
