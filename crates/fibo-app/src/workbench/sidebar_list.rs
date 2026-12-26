//! The sessions part of the left column, arranged by the chosen preset: 会话优先, 目录
//! or a plugin's (`fibo_core::sidebar`). Every preset reads the same `session_status`,
//! so what needs you is the same row in all of them.
use super::*;
use fibo_core::{
    content::LeftBehind,
    sidebar::{self as presets, Bucket, Detail, Grouping, Preset},
};

mod dense_row;
mod list_scroll;
mod pins;
mod prefs;
mod session_list;
mod session_menu;
mod session_row;
mod unlinked;

pub(super) use list_scroll::ListScroll;
pub(super) use prefs::SidebarPrefs;

/// How a row's second line opens when the session asks you something.
pub(super) const ASKS: &str = tk!("问你：");

/// A session the column lists: its shown state and whether it still asks for a look.
pub(super) type Listed<'a> = (&'a AgentSession, Status, bool);

pub(super) enum RowDetail {
    Text(String),
    Background(LeftBehind),
}

impl RowDetail {
    pub(super) fn prefix(mut self, prefix: &str) -> Self {
        let line = match &mut self {
            Self::Text(text) => text,
            Self::Background(background) => &mut background.line,
        };
        *line = format!("{prefix} · {line}");
        self
    }

    pub(super) fn into_text(self) -> String {
        match self {
            Self::Text(text) => text,
            Self::Background(background) => background.into_text(),
        }
    }

    pub(super) fn render(self, line: gpui::Div, local: bool) -> gpui::Div {
        let Self::Background(background) = self else {
            return line.truncate().child(self.into_text());
        };
        if !local || background.ports.is_empty() {
            return line.truncate().child(background.into_text());
        }

        line.flex()
            .items_center()
            .overflow_hidden()
            .child(div().min_w_0().truncate().child(background.port_line("")))
            .children(
                background
                    .ports
                    .into_iter()
                    .enumerate()
                    .flat_map(|(i, port)| {
                        let name = port.to_string();
                        let url = format!("http://127.0.0.1:{port}/");
                        let hint = t!("按住 Option（Alt）单击，在浏览器中打开");
                        let separator = (i > 0)
                            .then(|| div().flex_shrink_0().child(t!("、")).into_any_element());
                        let link = div()
                            .id(("local-port", usize::from(port)))
                            .debug_selector(move || format!("local-port-{port}"))
                            .role(gpui::accesskit::Role::Link)
                            .aria_label(url.clone())
                            .aria_description(hint)
                            .tooltip(super::diagnostics::tip(vec![hint.to_owned()]))
                            .flex_shrink_0()
                            .cursor_pointer()
                            .text_color(T::color(T::link()))
                            .underline()
                            .child(name)
                            .on_click(move |event, _, cx| {
                                if event.modifiers().alt {
                                    cx.stop_propagation();
                                    cx.open_url(&url);
                                }
                            })
                            .into_any_element();
                        separator.into_iter().chain(std::iter::once(link))
                    }),
            )
    }
}

#[cfg(all(test, debug_assertions, feature = "visual-test"))]
mod port_link_tests;

/// What a session row ends with: its state (or age, once seen), a text, or nothing.
pub(super) enum End {
    State,
    Text(String),
    Nothing,
}

/// 会话优先's sections: sessions just opened and not spoken to yet (on top, under no
/// heading), 要你处理 (asking, failed, or a finished turn to check), 在跑, the stopped
/// ones (stopped short or put off), and what has gone quiet, each newest first. `when` is the turn's start for a running row, so two running rows never trade
/// places while they print, and its last update otherwise.
pub(super) struct RecentOrder<R> {
    pub fresh: Vec<R>,
    pub need: Vec<R>,
    pub running: Vec<R>,
    pub stopped: Vec<R>,
    pub quiet: Vec<R>,
}
pub(super) fn recent_order<R: Copy>(rows: &[(R, Bucket, Status, u64)]) -> RecentOrder<R> {
    let pick = |keep: &dyn Fn(Bucket) -> bool, tier: &dyn Fn(Status) -> usize| {
        let mut picked: Vec<(R, usize, u64)> = rows
            .iter()
            .filter(|(_, b, _, _)| keep(*b))
            .map(|(r, _, g, when)| (*r, tier(*g), *when))
            .collect();
        picked.sort_by_key(|(_, tier, when)| (*tier, std::cmp::Reverse(*when)));
        picked.into_iter().map(|(r, _, _)| r).collect::<Vec<_>>()
    };
    let flat = |_: Status| 0;
    RecentOrder {
        // Not 已完成: nothing has happened in it yet (12-01).
        fresh: pick(&|b| b == Bucket::Fresh, &flat),
        // What asks you or failed before the finished turns waiting for your check
        // (`needs_order`), newest first inside each.
        need: pick(
            &|b| matches!(b, Bucket::Attention | Bucket::Done),
            &fibo_core::status_group::needs_order,
        ),
        running: pick(&|b| b == Bucket::Running, &flat),
        stopped: pick(&|b| b == Bucket::Stopped, &flat),
        quiet: pick(&|b| b == Bucket::Stale, &flat),
    }
}

/// Rows no longer moving, newest first, split at 24 hours: 今天 and 更早.
pub(super) fn split_today<R>(mut rows: Vec<(R, u64)>, now: u64) -> (Vec<R>, Vec<R>) {
    rows.sort_by_key(|(_, when)| std::cmp::Reverse(*when));
    let (today, older): (Vec<_>, Vec<_>) = rows
        .into_iter()
        .partition(|(_, when)| now.saturating_sub(*when) < 86_400);
    (
        today.into_iter().map(|(r, _)| r).collect(),
        older.into_iter().map(|(r, _)| r).collect(),
    )
}

impl Workbench {
    /// The group a listed row sits in: its state's bucket, except that 要你处理 holds only
    /// what `status::needs_you` counts, so the sidebar, the chip and the board agree. A
    /// row whose state would ask but is not the terminal's conversation any more (a
    /// resume not taken yet) waits with the stopped ones, its dot still saying why.
    /// A row's second line, as the chosen preset shows it, from the workbench `from` of
    /// the machine the session is on.
    pub(super) fn listed_detail(
        &self,
        from: &Workbench,
        l: &Listed,
        current: bool,
    ) -> Option<RowDetail> {
        match self.sidebar.preset().detail {
            Detail::Never => None,
            Detail::Always => from.row_detail(l.0, l.1),
            Detail::Attention => {
                (matches!(from.row_bucket(l), Bucket::Attention | Bucket::Running)
                    || l.1 == Status::Background
                    || from.in_background_only(l.0)
                    || current)
                    .then(|| from.row_detail(l.0, l.1))
                    .flatten()
            }
        }
    }
    pub(super) fn row_bucket(&self, l: &Listed) -> Bucket {
        match bucket(l.1) {
            Bucket::Attention if !self.workspace.needs_you(l.0, crate::model::time::now()) => {
                Bucket::Stopped
            }
            b => b,
        }
    }
}
pub(super) use fibo_core::status_group::bucket;
/// The state a bucket's summary shows its dot in.
fn bucket_group(b: Bucket) -> Status {
    match b {
        Bucket::Attention => Status::Waiting,
        Bucket::Running => Status::Running,
        Bucket::Done => Status::Review,
        Bucket::Stopped => Status::Paused,
        Bucket::Fresh => Status::Fresh,
        Bucket::Stale => Status::Stale,
    }
}

/// What a session row's right-click menu does.
#[derive(Clone)]
pub(super) enum SessionAction {
    Open,
    Continue,
    /// Pins or unpins this terminal.
    Pin(String),
    Rename,
    /// Closes this terminal's pane, asking first while its Agent runs.
    Close(String),
    /// 标记完成, 放弃 or 撤销结局: the same endings the session's card offers.
    Settle(Outcome, Box<ShownSession>),
}

/// The last path segment, as a folder is named.
fn folder_name(cwd: &str) -> String {
    Path::new(cwd)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| cwd.to_owned())
}

impl Workbench {
    /// Only the window owns the sidebar and the cross-machine queue. Keep the
    /// embedded workbench's title chip and palette in sync with both.
    pub(super) fn share_window_sidebar(
        &self,
        view: &Entity<Self>,
        beside: Option<f32>,
        cx: &mut Context<Self>,
    ) {
        let wants = Some(self.wants());
        let preset = Some(self.sidebar.preset().id.as_str());
        view.update(cx, |w, cx| {
            let h = &mut w.hosts;
            if (h.beside, h.window_wants, h.window_preset) != (beside, wants, preset) {
                h.beside = beside;
                h.window_wants = wants;
                h.window_preset = preset;
                cx.notify();
            }
        });
    }

    pub(super) fn choose_sidebar_preset(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.hosts.embedded {
            cx.emit(super::hosts::HostEvent::ChooseSidebarPreset(id.to_owned()));
            return;
        }
        self.sidebar.preset = id.to_owned();
        self.sidebar.toggled.clear();
        self.sidebar.motion.clear_folds();
        self.sidebar.motion.arrive_plain();
        self.sidebar.save_preset();
        cx.notify();
    }
    /// ⌘B: the column folds to a rail and back, as Claude's desktop app does.
    pub(super) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        // Drawn embedded, the sidebar is the window's.
        if self.hosts.embedded {
            cx.emit(super::hosts::HostEvent::ToggleSidebar);
            return;
        }
        self.sidebar.collapsed = !self.sidebar.collapsed;
        self.sidebar.save_collapsed();
        cx.notify();
    }
    /// A group's heading in the 状态 / 目录 presets: small, its count in monospace, no rule.
    pub(super) fn group_title(
        title: String,
        count: Option<usize>,
        cx: &Context<Self>,
    ) -> gpui::Div {
        Self::tinted_title(title, count, T::color(T::secondary()), cx)
    }
    /// A group's heading whose name is in `ink`: 要你处理 and 在跑 in their states' ink.
    pub(super) fn tinted_title(
        title: String,
        count: Option<usize>,
        ink: gpui::Hsla,
        cx: &Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .items_baseline()
            .gap(px(T::S6))
            .px(px(T::S8))
            .mt(px(T::S14))
            .mb(px(T::S2))
            .text_size(px(T::CHIP_SIZE))
            .child(
                div()
                    .font_family(T::UI_FONT)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(ink)
                    .child(title),
            )
            .when_some(count, |d, n| {
                d.child(
                    div()
                        .font_family(T::mono(cx).family)
                        .text_color(T::color(T::muted()))
                        .child(n.to_string()),
                )
            })
    }
    pub(super) fn section_title(title: String, count: usize) -> gpui::Div {
        div()
            .flex()
            .px(px(T::S8))
            .mt(px(T::S12))
            .mb(px(T::S2))
            .child(label(title).flex_1().text_size(px(T::CHIP_SIZE)))
            .child(label(count.to_string()).text_size(px(T::CHIP_SIZE)))
    }
    /// A group's heading in the chosen preset's look.
    pub(super) fn heading(&self, title: String, count: usize, cx: &Context<Self>) -> gpui::Div {
        if self.sidebar.dense() {
            Self::group_title(title, Some(count), cx)
        } else {
            Self::section_title(title, count)
        }
    }
    /// A folder's heading: its name, `1 需要你` in the error ink when something in it
    /// needs you, and its session count. A folder with nothing running or waiting is
    /// folded and dimmed; its path shows only while the pointer is on it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn folder_row(
        &self,
        cwd: &str,
        key: &str,
        count: usize,
        needs: usize,
        open: bool,
        active: bool,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let key = key.to_owned();
        let quiet = !active && needs == 0;
        let row_group = gpui::SharedString::from(format!("sidebar-{key}"));
        let mono = T::mono(cx).family;
        div()
            .id(row_group.clone())
            .group(row_group.clone())
            .h(px(T::ROW))
            .px(px(T::S8))
            .flex()
            .items_center()
            .gap(px(T::S6))
            .rounded(px(T::CONTROL_RADIUS))
            .cursor_pointer()
            .hover(|s| s.bg(T::color(T::raised())))
            .font_family(T::UI_FONT)
            .text_size(px(T::SMALL))
            .child(
                div()
                    .w(px(T::S12))
                    .flex_shrink_0()
                    .flex()
                    .justify_center()
                    .text_size(px(T::CHIP_SIZE))
                    .text_color(T::color(T::muted()))
                    .child(if open { "▾" } else { "▸" }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(px(T::SIDEBAR * 0.6))
                    .truncate()
                    .when(!quiet, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                    .text_color(T::color(if quiet { T::muted() } else { T::primary() }))
                    .child(folder_name(cwd)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(T::CHIP_SIZE))
                    .text_color(T::color(T::muted()))
                    .opacity(0.)
                    .group_hover(row_group, |s| s.opacity(1.))
                    .child(home_relative(&self.host, cwd)),
            )
            .when(needs > 0, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(T::CHIP_SIZE))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(Tone::Danger.ink())
                        .child(format!("{needs} {}", fibo_core::status::needs_you_word())),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono)
                    .text_size(px(T::CHIP_SIZE))
                    .text_color(T::color(T::muted()))
                    .child(count.to_string()),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_sidebar_group(&key, open, cx)))
            .into_any_element()
    }
    /// The switch over the list: one segment per preset.
    /// 会话 and its count, heading the list in every preset. The ≑ for choosing the
    /// view shows while the pointer is over the row, or while its menu is open, like the
    /// filter button in Claude's desktop sidebar; it sits on this one sidebar-wide row so
    /// it never reads as belonging to a single group.
    pub(super) fn sessions_header(&self, count: usize, cx: &Context<Self>) -> gpui::Div {
        let open = self.sidebar.view_menu.is_some();
        // Inside the heading's own padding, so its right edge stays in line with the
        // rows' 在跑 / 几分钟前 and no extra column opens on the right.
        let icon = div()
            .id("sidebar-view")
            .role(gpui::accesskit::Role::Button)
            .aria_label(t!("选择视图"))
            .my(px(-T::S4))
            .size(px(T::ICON_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(T::CONTROL_RADIUS))
            .cursor_pointer()
            .opacity(if open { 1. } else { T::VIEW_IDLE_OPACITY })
            .group_hover("sessions-header", |s| s.opacity(1.))
            .when(open, |d| d.bg(T::color(T::button_hover())))
            .hover(|s| s.bg(T::color(T::button_hover())))
            .child(
                gpui::svg()
                    .path("icons/sliders.svg")
                    .size(px(T::VIEW_GLYPH))
                    .text_color(T::color(T::secondary())),
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    this.sidebar.view_menu = match this.sidebar.view_menu {
                        Some(_) => None,
                        None => Some(gpui::point(event.position.x, event.position.y + px(T::S12))),
                    };
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        let head = if self.sidebar.preset().group == Grouping::Recent {
            // 会话优先 has no heading: its sections name themselves, and the view menu
            // sits in the column's foot.
            div()
        } else if self.sidebar.dense() {
            // 会话 3 on the left as the dense presets write it; the ≑ at the right end.
            Self::group_title(t!("会话").into(), Some(count), cx)
                .child(div().flex_1())
                .child(icon)
        } else {
            // 会话 … ≑ 8: the count keeps its column, the ≑ sits just before it.
            div()
                .flex()
                .items_center()
                .px(px(T::S8))
                .mt(px(T::S12))
                .mb(px(T::S2))
                .child(label(t!("会话")).flex_1().text_size(px(T::CHIP_SIZE)))
                .child(icon.mr(px(T::S4)))
                .child(label(count.to_string()).text_size(px(T::CHIP_SIZE)))
        };
        head.group("sessions-header")
    }
    /// The views to pick from, the current one ticked; picking one closes the menu.
    pub(super) fn view_menu_view(
        &self,
        position: gpui::Point<gpui::Pixels>,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let chosen = self.sidebar.preset().id.clone();
        let entries = self
            .sidebar_presets()
            .map(|p| {
                let id = p.id.clone();
                let on = p.id == chosen;
                div()
                    .id(gpui::SharedString::from(format!("sidebar-preset-{}", p.id)))
                    .role(gpui::accesskit::Role::Button)
                    .aria_label(fibo_core::i18n::say(&p.name).to_owned())
                    .h(px(T::ROW))
                    .px(px(T::S8))
                    .flex()
                    .items_center()
                    .gap(px(T::S8))
                    .rounded(px(T::CONTROL_RADIUS))
                    .text_size(px(T::SMALL))
                    .cursor_pointer()
                    .hover(|s| s.bg(T::color(T::button_hover())))
                    .child(
                        div()
                            .flex_1()
                            .child(fibo_core::i18n::say(&p.name).to_owned()),
                    )
                    .when(on, |d| {
                        d.child(div().text_color(T::color(T::link())).child("✓"))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sidebar.view_menu = None;
                        this.choose_sidebar_preset(&id, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        self.popup(position, entries, cx, |this| this.sidebar.view_menu = None)
    }
}

#[cfg(test)]
mod recent_tests;
