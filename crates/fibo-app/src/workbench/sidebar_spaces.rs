//! The space chips, which narrow the list below them to one space, and the line above a
//! plugin's flat list or a dense list that keeps to one space.
use super::*;

/// 「新空间」, or 「新空间 2」 and on when that name is taken.
pub(super) fn new_space_name(spaces: &[Space]) -> String {
    (1..)
        .map(|i| match i {
            1 => t!("新空间").to_owned(),
            i => t!("新空间 {i}", i),
        })
        .find(|name| !spaces.iter().any(|s| &s.name == name))
        .unwrap_or_default()
}
impl Workbench {
    /// `-spaces`: every other sample terminal moves to the second space, so a list over
    /// every space has two to show; `-onespace` then narrows it to the second.
    #[cfg(feature = "visual-test")]
    pub(super) fn visual_spread_spaces(&mut self, flag: Option<&str>) {
        if !matches!(flag, Some("spaces" | "onespace")) {
            return;
        }
        let Some(other) = self.workspace.spaces.get(1).map(|s| s.id.clone()) else {
            return;
        };
        let moved: Vec<String> = (0..20).step_by(2).map(|i| format!("dense-t{i}")).collect();
        for t in &mut self.workspace.terminals {
            if moved.contains(&t.id) {
                t.space = other.clone();
            }
        }
        self.facts.forget();
        self.sidebar.space_filter = (flag == Some("onespace")).then_some(other);
    }
    /// `-bare`: narrowed to a space whose only row is a terminal no conversation is tied
    /// to; `-bareold`: to one whose only session is old, so 更早 opens the list unheaded.
    #[cfg(feature = "visual-test")]
    pub(super) fn visual_bare_space(&mut self, flag: Option<&str>) {
        if !matches!(flag, Some("bare" | "bareold")) {
            return;
        }
        let Some(other) = self.workspace.spaces.get(1).map(|s| s.id.clone()) else {
            return;
        };
        if flag == Some("bareold") {
            // Forty days old in the fixture, so it lands under 更早.
            if let Some(t) = self
                .workspace
                .terminals
                .iter_mut()
                .find(|t| t.id == "dense-t11")
            {
                t.space = other.clone();
            }
        } else {
            let id = "dense-bare".to_owned();
            let terminal = self.workspace.terminals.iter().find(|t| t.id == "dense-t0");
            let tab = self.workspace.tabs.iter().find(|t| t.id == "dense");
            let (Some(mut terminal), Some(mut tab)) = (terminal.cloned(), tab.cloned()) else {
                return;
            };
            terminal.id = id.clone();
            terminal.space = other.clone();
            tab.id = id.clone();
            tab.space = other.clone();
            tab.layout = Some(fibo_core::layout::Layout::Leaf(id.clone()));
            self.workspace.terminals.push(terminal);
            self.workspace.tabs.push(tab);
            let mut recognition = self.store.recognition().clone();
            recognition.terminal_notes.insert(
                id,
                fibo_core::protocol::TerminalNote {
                    note: "claude-code".into(),
                    why: t!("样例：没有关联对话的终端").into(),
                },
            );
            self.store
                .set_recognition(recognition, self.workspace.revision);
        }
        self.facts.forget();
        self.sidebar.space_filter = Some(other);
    }
    pub(super) fn first_agent(&self) -> Agent {
        self.tasks
            .last_agent
            .unwrap_or(self.workspace.settings.default_agent)
    }
    /// The window wears the current space's theme; asked on every render, and cheap.
    pub(super) fn follow_space_theme(&self, cx: &mut Context<Self>) {
        use crate::ui::space_themes;
        if space_themes::needs_follow(&self.nav.space, cx) {
            let space = self.nav.space.clone();
            cx.defer(move |cx| space_themes::follow(&space, cx));
        }
    }
    /// The space menu's 主题 row and, unfolded, every theme to give this space.
    pub(super) fn space_theme_rows(&self, id: &str, cx: &Context<Self>) -> Vec<gpui::AnyElement> {
        use crate::ui::{
            space_themes::{self, SpaceThemes},
            themes::Themes,
        };
        let Some(spaces) = cx.try_global::<SpaceThemes>() else {
            return vec![];
        };
        let Some(themes) = cx.try_global::<Themes>() else {
            return vec![];
        };
        let on = spaces.of(id);
        let named = on.and_then(|on| themes.get(on)).map(|e| e.name.as_str());
        let mut rows = vec![
            button(
                "space-menu-theme",
                t!(
                    "主题：{theme} {arrow}",
                    theme = named.unwrap_or(t!("跟随外观")),
                    arrow = if spaces.menu_open { "▾" } else { "▸" }
                ),
            )
            .w_full()
            .justify_start()
            .border_0()
            .on_click(cx.listener(|_, _, _, cx| {
                space_themes::toggle_menu(cx);
                cx.notify();
            }))
            .into_any_element(),
        ];
        if !spaces.menu_open {
            return rows;
        }
        let choices = std::iter::once((None, t!("跟随外观").to_owned())).chain(
            themes
                .entries
                .iter()
                .map(|e| (Some(e.id.clone()), e.name.clone())),
        );
        for (i, (theme, name)) in choices.enumerate() {
            let picked = theme.as_deref() == on;
            let space = id.to_owned();
            rows.push(
                button(
                    gpui::SharedString::from(format!("space-theme-{i}")),
                    format!("{} {name}", if picked { "✓" } else { not_ui!("　") }),
                )
                .w_full()
                .justify_start()
                .border_0()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.layout.space_menu = None;
                    space_themes::toggle_menu(cx);
                    if let Err(error) = space_themes::set(&space, theme.as_deref(), cx) {
                        eprintln!("fibo: {error}");
                    }
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        rows
    }
    /// With `all_spaces` the chips above say all of that, so only the todos stay here.
    /// The dense presets' top line: the space shown, `▾` opening the space menu (switch,
    /// add, rename, folder, remove), a badge when another space needs you, and the
    /// space's todos as a small `待办 3` that unfolds them below.
    pub(super) fn space_line(&self, all_spaces: bool, cx: &Context<Self>) -> gpui::Div {
        let shown = if self.board_in_front() {
            self.overview.local_space().map(str::to_owned)
        } else {
            Some(self.nav.space.clone())
        };
        let space = shown
            .as_ref()
            .and_then(|id| self.workspace.spaces.iter().find(|s| &s.id == id));
        let line = div()
            .flex()
            .items_center()
            .gap(px(T::S4))
            .pb(px(T::S4))
            .font_family(T::UI_FONT);
        if let Some((_, field, _)) = self.layout.renaming_space.as_ref().filter(|_| !all_spaces) {
            return line.child(
                div()
                    .flex_1()
                    .h(px(T::ROW))
                    .px(px(T::S8 - T::BORDER_WIDTH))
                    .rounded(px(T::CONTROL_RADIUS))
                    .bg(T::color(T::raised()))
                    .border(px(T::BORDER_WIDTH))
                    .border_color(T::color(T::focus()))
                    .text_size(px(T::SMALL))
                    .child(field.clone()),
            );
        }
        let facts = self.facts();
        let elsewhere = self
            .workspace
            .spaces
            .iter()
            .filter(|s| shown.as_deref() != Some(s.id.as_str()))
            .map(|s| facts.space_counts(&s.id))
            .map(|c| c.waiting + c.errors)
            .sum::<usize>();
        let name = space.map_or_else(|| t!("全部空间").to_owned(), |s| s.name.clone());
        let todos = self.space_todos().0.len();
        let open = self.tasks.todos_open;
        line.when(!all_spaces, |line| {
            line.child(
                button("space-switch", "")
                    .aria_label(t!("空间 {name}，点开切换或新建", name))
                    .min_w_0()
                    .px(px(T::S8))
                    .gap(px(T::S6))
                    .justify_start()
                    .border_0()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(T::color(T::primary()))
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(T::CHIP_SIZE))
                            .text_color(T::color(T::muted()))
                            .child("▾"),
                    )
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                            this.layout.space_menu = Some((this.nav.space.clone(), event.position));
                            this.layout.space_switch = true;
                            this.layout.space_removing = false;
                            this.layout.space_quieting = false;
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
        })
        .when(!all_spaces && elsewhere > 0, |d| {
            d.child(
                badge(Status::Error, elsewhere)
                    .flex_shrink_0()
                    .font_family(T::mono_family(cx)),
            )
        })
        .child(div().flex_1())
        .child(
            button("todos-toggle", t!("待办 {todos}", todos))
                .aria_label(if open {
                    t!("收起待办")
                } else {
                    t!("展开待办")
                })
                .flex_shrink_0()
                .h(px(T::ICON_HEIGHT))
                .px(px(T::S6))
                .border_0()
                .text_size(px(T::CHIP_SIZE))
                .text_color(T::color(if open { T::primary() } else { T::secondary() }))
                .when(open, |d| d.bg(T::color(T::raised())))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.tasks.todos_open = !this.tasks.todos_open;
                    cx.notify();
                })),
        )
        .child(
            button("sidebar-new-task", not_ui!("＋"))
                .aria_label(t!("新待办"))
                .flex_shrink_0()
                .h(px(T::ICON_HEIGHT))
                .px(px(T::S6))
                .border_0()
                .text_size(px(T::CHIP_SIZE))
                .text_color(T::color(T::link()))
                .on_click(cx.listener(|this, _, window, cx| this.show_quick_task(window, cx))),
        )
    }
    pub(super) fn space_tiles(&self, cx: &Context<Self>) -> Vec<gpui::AnyElement> {
        use crate::ui::theme::Flat as F;
        let mut out: Vec<gpui::AnyElement> = vec![];
        // The spaces as chips that wrap: each its colors, its name and how many of its
        // sessions need you. A click narrows the list below to that space (and shows it on
        // the right); a second click lists every space again.
        let filter = self.space_filter().map(str::to_owned);
        let needs = crate::model::session_state::needs_by_space(&self.workspace);
        let mut chips = div()
            .flex()
            .flex_wrap()
            .gap(px(F::CHIP_GAP))
            .px(px(T::S12))
            .pt(px(T::S10))
            .pb(px(T::S2))
            .font_family(T::UI_FONT);
        let attended =
            (self.workspace.spaces.iter()).filter(|s| !self.workspace.space_quiet(&s.id));
        for space in attended {
            let id = space.id.clone();
            if let Some((_, field, _)) = self
                .layout
                .renaming_space
                .as_ref()
                .filter(|(s, ..)| s.id == id)
            {
                // Named in place: the chip widens into a field until Enter.
                chips = chips.child(
                    div()
                        .w_full()
                        .h(px(T::ICON_HEIGHT + T::S4))
                        .px(px(T::S8 - T::BORDER_WIDTH))
                        .flex()
                        .items_center()
                        .gap(px(T::S6))
                        .rounded(px(T::CONTROL_RADIUS))
                        .bg(T::color(T::raised()))
                        .border(px(T::BORDER_WIDTH))
                        .border_color(T::color(T::focus()))
                        .text_size(px(T::SMALL))
                        .child(self.space_dot(&space.id, T::S10))
                        .child(div().flex_1().min_w_0().h_full().child(field.clone())),
                );
                continue;
            }
            let on = filter.as_deref() == Some(id.as_str());
            let dimmed = filter.is_some() && !on;
            let missing = super::dir_seen::space_dir_missing_async(&self.host, space, cx);
            let need = needs.get(id.as_str()).copied().unwrap_or(0);
            let fix = id.clone();
            chips = chips.child(
                div()
                    .id(gpui::SharedString::from(format!("space-{id}")))
                    .role(gpui::accesskit::Role::Button)
                    .aria_label(if missing {
                        t!("{name}，目录不在了，点一下重新选择", name = space.name)
                    } else if on {
                        t!("{name}，正在只看这个空间，点一下看全部", name = space.name)
                    } else {
                        t!("只看 {name}", name = space.name)
                    })
                    .h(px(F::CHIP))
                    .max_w_full()
                    .pl(px(T::S6))
                    .pr(px(T::S8))
                    .flex()
                    .items_center()
                    .gap(px(F::CHIP_GAP))
                    .rounded(px(F::CHIP / 2.))
                    .border(px(T::BORDER_WIDTH))
                    .border_color(T::color(if on {
                        F::chip_on_line()
                    } else {
                        F::chip_line()
                    }))
                    .when(on, |d| d.bg(T::color(F::chip_on())))
                    .when(dimmed, |d| d.opacity(0.5))
                    .cursor_pointer()
                    .hover(|s| s.border_color(T::color(F::chip_on_line())).opacity(1.))
                    .child(
                        self.space_dot(&space.id, F::CHIP_DOT).relative().child(
                            (self.sidebar.motion)
                                .mark_spot(&format!("space:{id}"), false)
                                .absolute()
                                .size_full(),
                        ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(F::CHIP_TEXT))
                            .line_height(px(F::LINE_SMALL))
                            .text_color(if missing {
                                Tone::Danger.ink()
                            } else if on {
                                T::color(F::bright())
                            } else {
                                T::color(F::quiet())
                            })
                            .child(space.name.clone()),
                    )
                    .when(need > 0, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .min_w(px(F::BADGE))
                                .h(px(F::BADGE))
                                .px(px(T::S4))
                                .rounded(px(F::BADGE / 2.))
                                .bg(Status::Waiting.colors().0)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(F::BADGE_TEXT))
                                .line_height(px(F::BADGE))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(T::color(T::WHITE))
                                .child(need.to_string()),
                        )
                    })
                    .tooltip(super::diagnostics::tip(vec![if missing {
                        t!("目录不在了，点一下重新选择").to_owned()
                    } else {
                        format!("{} · {}", space.name, space.cwd)
                    }]))
                    .on_mouse_down(gpui::MouseButton::Right, {
                        let id = id.clone();
                        cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                            this.layout.space_menu = Some((id.clone(), event.position));
                            this.layout.space_switch = false;
                            this.layout.space_removing = false;
                            this.layout.space_quieting = false;
                            cx.stop_propagation();
                            cx.notify();
                        })
                    })
                    .on_click(
                        cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            if missing {
                                this.choose_space_dir(Some(fix.clone()), window, cx);
                                return;
                            }
                            if event.click_count() == 2 {
                                this.rename_space(&id, window, cx);
                                return;
                            }
                            this.toggle_space_filter(&id, cx);
                        }),
                    ),
            );
        }
        // A new space is the last chip: a dashed ring with a plus.
        chips = chips.child(
            div()
                .id("add-space")
                .role(gpui::accesskit::Role::Button)
                .aria_label(t!("新建空间"))
                .size(px(F::CHIP))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border(px(T::BORDER_WIDTH))
                .border_dashed()
                .border_color(T::color(F::chip_on_line()))
                .cursor_pointer()
                .hover(|s| s.bg(T::color(F::chip_on())))
                .text_size(px(T::SMALL))
                .text_color(T::color(F::third()))
                .child("+")
                .on_click(cx.listener(|this, _, window, cx| this.new_space(window, cx))),
        );
        out.push(chips.into_any_element());
        // Narrowed to one space: what it is, its folder's branch, and the way back.
        if let Some(space) = filter
            .as_deref()
            .and_then(|f| self.workspace.spaces.iter().find(|s| s.id == f))
        {
            out.push(
                self.space_scope_line(&space.name, &space.cwd, None, cx)
                    .into_any_element(),
            );
        }
        out
    }

    pub(super) fn space_scope_line(
        &self,
        name: &str,
        dir: &str,
        remote: Option<usize>,
        cx: &Context<Self>,
    ) -> gpui::Div {
        use crate::ui::theme::Flat as F;
        let (git, clear_id) = match remote {
            Some(i) => (
                self.space_owner(i)
                    .map(|owner| owner.read(cx).branch_status(dir, true, cx))
                    .unwrap_or_default(),
                format!("machine-space-clear-{i}"),
            ),
            None => (
                self.branch_status(dir, true, cx),
                "space-filter-clear".to_owned(),
            ),
        };
        // A line of text, not a box: the chip above already marks the space, and a box
        // here reads as a row that is nearly but not quite as wide as the rows below.
        // Its text sits on the column their state marks and headings sit on.
        let edge = if remote.is_some()
            || self.sidebar.preset().group == fibo_core::sidebar::Grouping::Recent
        {
            F::EDGE
        } else {
            T::S16
        };
        div()
            .mt(px(T::S8))
            // Not every list opens with a heading's own space above it.
            .mb(px(T::S4))
            .mx(px(edge))
            .flex()
            .items_center()
            .gap(px(T::S6))
            .text_size(px(T::SMALL))
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(T::color(F::third()))
                    .child(t!("只看")),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(T::color(F::bright()))
                    .child(name.to_owned()),
            )
            .when_some(git.name, |d, branch| {
                d.child(
                    label(branch)
                        .min_w_0()
                        .truncate()
                        .text_size(px(F::TAG))
                        .text_color(T::color(F::third())),
                )
            })
            .when_some(
                git.upstream.and_then(super::divergence::divergence_label),
                |d, counts| {
                    d.child(
                        label(counts)
                            .flex_shrink_0()
                            .text_size(px(F::TAG))
                            .text_color(T::color(F::third()))
                            .font_features(T::tabular()),
                    )
                },
            )
            .child(div().flex_1().min_w(px(T::S8)))
            .child(
                // Not `button()`: it sets a hover of its own, and a second one panics.
                div()
                    .id(gpui::SharedString::from(clear_id))
                    .role(gpui::accesskit::Role::Button)
                    .aria_label(t!("看全部空间"))
                    .flex_shrink_0()
                    .h(px(T::ICON_HEIGHT))
                    .flex()
                    .items_center()
                    .text_size(px(F::TAG))
                    .text_color(T::color(F::third()))
                    .cursor_pointer()
                    .hover(|s| s.text_color(T::color(F::bright())))
                    .child(t!("看全部"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if remote.is_some() {
                            this.sidebar.machine_space = None;
                        } else {
                            this.sidebar.space_filter = None;
                        }
                        cx.notify();
                    })),
            )
    }
}
