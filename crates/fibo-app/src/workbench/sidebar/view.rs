//! The column itself: its header, search, spaces and sessions, and its foot.
use super::*;

impl Workbench {
    pub(in crate::workbench) fn sidebar_view(
        &self,
        space_name: &str,
        cx: &Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        // Collapsed means gone: the toggle moves to the main title row.
        if self.sidebar.collapsed {
            return None;
        }
        let dense = self.sidebar.dense();
        // 会话优先, the default: the spaces as lettered tiles on top, then every space's
        // sessions in one list, each row naming its space.
        let recent = self.sidebar.preset().group == fibo_core::sidebar::Grouping::Recent;
        let all_spaces = self.sidebar.preset().all_spaces();
        let mut sidebar = div()
            .id("sidebar-content")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.sidebar.scroll.handle)
            .when(!recent, |d| {
                d.px(px(T::S8))
                    .py(px(if dense { T::S8 } else { T::S12 }))
                    .gap(px(T::S2))
            })
            .when(recent, |d| d.pb(px(T::S12)))
            .flex()
            .flex_col()
            .font_features(super::diagnostics::tabular());
        if recent {
            sidebar = sidebar.children(self.column_top(cx));
        } else if dense {
            // The chips' own margins are the flat column's, which has no padding of its own.
            sidebar = sidebar
                .when(all_spaces, |d| {
                    d.child(div().mx(px(-T::S8)).children(self.space_tiles(None, cx)))
                })
                .child(self.space_line(all_spaces, cx));
        } else {
            sidebar = sidebar.child(
                div()
                    .flex()
                    .px(px(T::S8))
                    .mb(px(T::S4))
                    .child(label(t!("空间")).flex_1())
                    .child(label(self.workspace.spaces.len().to_string())),
            );
        }
        let facts = self.facts();
        for space in
            (self.workspace.spaces.iter()).filter(|s| !dense && !self.workspace.space_quiet(&s.id))
        {
            let id = space.id.clone();
            let active = self.space_active(&id);
            let counts = facts.space_counts(&id);
            let (count, waiting, errors, group) =
                (counts.count, counts.waiting, counts.errors, counts.group());
            if let Some((_, field, _)) = self
                .layout
                .renaming_space
                .as_ref()
                .filter(|(s, ..)| s.host.is_none() && s.id == id)
            {
                // Named in place, like a tab: the row keeps its height and dot, and only
                // the name turns editable, outlined so the edit is plain to see.
                sidebar = sidebar.child(
                    div()
                        .h(px(T::ROW))
                        .px(px(T::S8 - T::BORDER_WIDTH))
                        .flex()
                        .items_center()
                        .gap(px(T::S8))
                        .rounded(px(T::CONTROL_RADIUS))
                        .bg(T::color(T::raised()))
                        .border(px(T::BORDER_WIDTH))
                        .border_color(T::color(T::focus()))
                        .text_size(px(T::SMALL))
                        .child(dot(group))
                        .child(div().flex_1().min_w_0().h_full().child(field.clone())),
                );
                continue;
            }
            let git = self.branch_status(&space.cwd, true, cx);
            let missing = super::dir_seen::space_dir_missing_async(&self.host, space, cx);
            sidebar = sidebar.child(
                button(gpui::SharedString::from(format!("space-{id}")), "")
                    .aria_label(space.name.clone())
                    .gap(px(T::S8))
                    .child(dot(group))
                    .child(div().min_w_0().truncate().child(space.name.clone()))
                    // The branch the space's directory is on.
                    .when_some(git.name, |d, branch| {
                        d.child(
                            label(branch)
                                .min_w_0()
                                .max_w(px(T::SIDEBAR * 0.4))
                                .truncate()
                                .text_size(px(T::CHIP_SIZE))
                                .text_color(T::color(T::muted())),
                        )
                    })
                    .when_some(
                        git.upstream.and_then(super::divergence::divergence_label),
                        |d, counts| {
                            d.child(
                                label(counts)
                                    .flex_shrink_0()
                                    .text_size(px(T::CHIP_SIZE))
                                    .text_color(T::color(T::muted()))
                                    .font_features(T::tabular()),
                            )
                        },
                    )
                    // A deleted worktree leaves the space pointing nowhere; new terminals
                    // fall back to home, and a click here picks the folder again.
                    .when(missing, |d| {
                        let id = id.clone();
                        d.child(
                            button(
                                gpui::SharedString::from(format!("space-missing-{id}")),
                                t!("目录不在了"),
                            )
                            .aria_label(t!("重新选择 {name} 的目录", name = space.name))
                            .flex_shrink_0()
                            .h(px(T::ICON_HEIGHT))
                            .px(px(T::S4))
                            .border_0()
                            .rounded(px(T::CHIP_RADIUS))
                            .bg(T::color(T::chip()))
                            .text_size(px(T::CHIP_SIZE))
                            .text_color(T::color(T::secondary()))
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation()
                            })
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.choose_space_dir(Some(id.clone()), window, cx);
                                },
                            )),
                        )
                    })
                    .justify_start()
                    .px(px(T::S8))
                    .border_0()
                    .when(active, |s| s.bg(T::color(T::raised())))
                    .child(div().flex_1())
                    .when(waiting > 0, |d| d.child(badge(Status::Waiting, waiting)))
                    .when(errors > 0, |d| d.child(badge(Status::Error, errors)))
                    .child(
                        label(count.to_string())
                            .flex_shrink_0()
                            .text_size(px(T::CHIP_SIZE))
                            .text_color(T::color(T::muted())),
                    )
                    .map(|d| self.space_menu_on(d, SpaceFilter::local(id.clone()), cx))
                    .on_click(
                        cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            if event.click_count() == 2 {
                                this.rename_space(SpaceFilter::local(id.clone()), window, cx);
                                return;
                            }
                            this.pick_space(&id, cx);
                        }),
                    ),
            );
        }
        if !dense {
            sidebar = sidebar.child(
                button("add-space", t!("＋ 空间"))
                    .border_0()
                    .justify_start()
                    .text_color(T::color(T::muted()))
                    .on_click(cx.listener(|this, _, _, cx| this.new_space_on(None, cx))),
            );
        }
        // Sorted by what each row shows. Within a state, newest started first: the
        // host keeps sessions in creation order, while `updated` ticks with every
        // output line and would move rows under the pointer.
        // Only sessions open in a tab; closed ones live in the overview, ready to resume.
        let local_hidden = self.local_hidden();
        let in_space: Vec<_> = self
            .workspace
            .agent_sessions
            .iter()
            .map(|s| &**s)
            .enumerate()
            .filter(|(_, s)| {
                !local_hidden
                    && self.session_hidden(s).is_none()
                    && match (all_spaces, self.space_filter()) {
                        (true, None) => true,
                        (true, Some(only)) => self.workspace.session_space(s) == Some(only),
                        (false, _) => {
                            self.workspace.session_space(s) == Some(self.nav.space.as_str())
                        }
                    }
            })
            .collect();
        // A WASM preset (and 会话优先) only needs the newest `CLOSED_SHOWN` closed sessions;
        // pick top-K by timestamp first so we skip computing `session_status` on hundreds of
        // older closed sessions, and only count `closed_recently` when the preset does not
        // own closed rows itself.
        let mut closed_all: Vec<_> = in_space
            .iter()
            .filter(|(_, s)| self.session_closed(s))
            .map(|(i, s)| (*s, self.session_updated(s), *i))
            .collect();
        let ended_total = closed_all.len();
        let keep = super::sidebar_wasm::CLOSED_SHOWN;
        let top_ended: &[(&AgentSession, u64, usize)] = if closed_all.len() > keep {
            let (head, _, _) = closed_all
                .select_nth_unstable_by_key(keep, |(_, at, i)| (std::cmp::Reverse(*at), *i));
            head.sort_unstable_by_key(|(_, at, i)| (std::cmp::Reverse(*at), *i));
            head
        } else {
            closed_all.sort_unstable_by_key(|(_, at, i)| (std::cmp::Reverse(*at), *i));
            &closed_all
        };
        let ended = super::sidebar_wasm::Closed {
            total: ended_total,
            rows: top_ended
                .iter()
                .map(|(s, ..)| {
                    let (g, attention) = session_status(&self.workspace, &self.attention.unseen, s);
                    (*s, g, attention)
                })
                .collect(),
        };
        let mut sessions: Vec<_> = in_space
            .into_iter()
            .filter(|(_, s)| self.session_open(s))
            .map(|(i, s)| {
                let (g, attention) = session_status(&self.workspace, &self.attention.unseen, s);
                (s, g, attention, i)
            })
            .collect();
        // Newest first inside a tier, by the time the row shows. Live work keys on when
        // its turn began, which holds still while it prints, so two running rows never
        // trade places under the pointer.
        sessions.sort_by_key(|(s, g, attention, i)| {
            (
                sidebar_rank(*g, *attention),
                std::cmp::Reverse(self.row_time(s, *g)),
                std::cmp::Reverse(*i),
            )
        });
        // The one row lit: what is in front, wherever the view went (a peek, another
        // machine drawn here, this machine's focused pane).
        let current = self.in_front(cx);
        // Agents running in a tab here that no evidence has tied to a conversation yet:
        // listed rather than missing, so a CLI Fibo cannot read is never silent.
        // A program that reports its own status (OSC 7501) is listed the same way, its dot
        // saying what it reported.
        let mut unread = self.unlinked_in(|terminal| {
            !local_hidden
                && self.workspace.terminal_tab(terminal).is_some_and(|tab| {
                    match (all_spaces, self.space_filter()) {
                        (true, None) => true,
                        (true, Some(only)) => tab.space == only,
                        (false, _) => tab.space == self.nav.space,
                    }
                })
        });
        unread.extend(self.listed_remote_unlinked(cx));
        unread.sort_by(|a, b| a.terminal.cmp(&b.terminal));
        if !local_hidden {
            sidebar = sidebar.child(
                div()
                    .when(recent, |d| d.px(px(T::S8)))
                    .child(self.todos_view(space_name, dense, cx)),
            );
        }
        // Sessions only: the terminals with none count under their own heading.
        let listed_count = sessions.len();
        sidebar = sidebar.child(self.sessions_header(listed_count, cx));
        let listed = sessions.into_iter().map(|(s, g, a, _)| (s, g, a)).collect();
        let (rows, more, owns_closed) = self.session_list(listed, &ended, current.as_deref(), cx);
        // The combined list can have remote or ended rows with no local sessions.
        let empty = listed_count == 0 && unread.is_empty() && rows.is_empty();
        if empty
            && let Some(filter) = &self.sidebar.space_filter
            && empty_space_shown(
                filter.host.is_none(),
                local_hidden,
                self.machine_scope().is_some(),
            )
        {
            sidebar = sidebar.child(self.empty_space(filter.clone(), cx));
        } else if !local_hidden && empty {
            sidebar = sidebar.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(T::S8))
                    .mt(px(T::S20))
                    .px(px(T::S16))
                    .child(
                        div()
                            .text_size(px(T::S16))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(T::color(T::primary()))
                            .child(t!("还没有会话")),
                    )
                    .child(label(t!("从右侧启动 Agent，开始任务")).text_size(px(T::BODY_SIZE))),
            );
        }
        // After the rows are made: it takes the marks they left.
        sidebar = sidebar
            .child(self.list_watch(current.clone()))
            .children(self.moving_rows(rows));
        if more > 0 {
            sidebar = sidebar.child(
                button(
                    "sidebar-more-sessions",
                    t!("另有 {more} 个 · 鸟瞰全部", more),
                )
                .border_0()
                .justify_start()
                .when(recent, |d| d.mx(px(T::S8)))
                .text_size(px(T::META))
                .text_color(T::color(T::link()))
                .on_click(cx.listener(|this, _, _, cx| this.show_overview(cx))),
            );
        }
        if !owns_closed {
            let closed = closed_all
                .iter()
                .filter(|(s, ..)| closed_recently(&self.workspace, s))
                .count();
            if closed > 0 {
                sidebar = sidebar.child(
                    button(
                        "sidebar-closed-sessions",
                        if dense {
                            t!(
                                "已关闭 {closed} · {key} 找回",
                                closed,
                                key = crate::keymap::keycap(cx, crate::keymap::Action::Search)
                            )
                        } else {
                            t!("已关闭 {closed} 个 · 点开接着聊", closed)
                        },
                    )
                    .border_0()
                    .justify_start()
                    .when(dense, |d| {
                        d.mt(px(T::S8)).px(px(T::S8)).font_family(T::UI_FONT)
                    })
                    .when(recent, |d| {
                        use crate::ui::theme::Flat as F;
                        d.mx(px(F::ROW_EDGE)).px(px(F::ROW_PAD))
                    })
                    .text_size(px(T::META))
                    .text_color(T::color(T::muted()))
                    .on_click(cx.listener(|this, _, _, cx| this.show_closed(cx))),
                );
            }
        }
        // Last of this machine's list, so 另有 and 已关闭 stay with the sessions they count.
        sidebar = sidebar.children(self.unlinked_rows(unread, recent, cx));
        sidebar = sidebar.children(self.after_local_list(recent, cx));
        if recent {
            return Some(self.flat_column(sidebar, cx));
        }
        Some(
            div()
                .id("sidebar")
                .w(px(T::SIDEBAR))
                .h_full()
                .min_h_0()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .overflow_hidden()
                .bg(T::surface(T::sidebar()))
                .border_r(px(T::BORDER_WIDTH))
                .border_color(T::color(T::border()))
                // The window's top edge: the traffic lights and the name, then search
                // (⌘P) and the button that folds the column away.
                .child(
                    div()
                        .h(px(T::TOP))
                        .flex_shrink_0()
                        .pl(px(T::TRAFFIC_LIGHT_INSET))
                        .pr(px(T::S8))
                        .flex()
                        .items_center()
                        .gap(px(T::S4))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(T::CHIP_SIZE))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(T::color(T::secondary()))
                                .child("FIBO"),
                        )
                        .child(self.title_drag_area(cx))
                        .child(self.sidebar_toggle(cx)),
                )
                .child(self.sidebar_search(cx))
                .child(sidebar)
                .child(self.sidebar_foot(cx)),
        )
    }
    /// Under the column's top edge: a field-like search that opens ⌘P.
    fn sidebar_search(&self, cx: &Context<Self>) -> gpui::Div {
        div().flex_shrink_0().px(px(T::S12)).pb(px(T::S4)).child(
            div()
                .id("global-search")
                .role(gpui::accesskit::Role::Button)
                .aria_label(t!("搜索会话、空间或原话"))
                .h(px(T::ROW))
                .px(px(T::S10))
                .flex()
                .items_center()
                .gap(px(T::S8))
                .rounded(px(T::CONTROL_RADIUS))
                .border(px(T::BORDER_WIDTH))
                .border_color(T::color(T::border()))
                .cursor_pointer()
                .hover(|s| s.bg(T::color(T::raised())))
                .text_color(T::color(T::muted()))
                .child(
                    gpui::svg()
                        .path("icons/search.svg")
                        .size(px(T::S12 + 1.))
                        .text_color(T::color(T::muted())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(T::SMALL))
                        .child(t!("找会话、空间或原话")),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(T::mono_family(cx))
                        .text_size(px(T::CHIP_SIZE))
                        .child(crate::keymap::keycap(cx, crate::keymap::Action::Search)),
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx))),
        )
    }
    /// The column's foot, one line: the key to the next session that needs you on the
    /// left; the space's todos, the view, pairing a phone and settings as quiet buttons.
    fn sidebar_foot(&self, cx: &Context<Self>) -> gpui::Div {
        let todos = self
            .workspace
            .tasks
            .iter()
            .filter(|t| t.space == self.nav.space)
            .count();
        let todos_open = self.tasks.todos_open;
        let view_open = self.sidebar.view_menu.is_some();
        let mono = T::mono_family(cx);
        let icon = |id: &'static str, path: &'static str, name: &'static str| {
            icon_button(id, path, name)
                .size(px(T::ICON_HEIGHT + T::S4))
                .text_color(T::color(T::secondary()))
                .tooltip(move |_, cx| cx.new(|_| super::render::TextTip(name.into())).into())
        };
        div()
            .flex_shrink_0()
            .h(px(T::ROW + T::S12))
            .pl(px(T::S14))
            .pr(px(T::S8))
            .flex()
            .items_center()
            .gap(px(T::S2))
            .border_t(px(T::BORDER_WIDTH))
            .border_color(T::color(T::border()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(T::S6))
                    .text_size(px(T::CHIP_SIZE))
                    .text_color(T::color(T::muted()))
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(T::S4))
                            .rounded(px(T::S4))
                            .border(px(T::BORDER_WIDTH))
                            .border_color(T::color(T::control()))
                            .font_family(mono)
                            .text_color(T::color(T::secondary()))
                            .child(crate::keymap::keycap(
                                cx,
                                crate::keymap::Action::NextWaiting,
                            )),
                    )
                    .child(div().min_w_0().truncate().child(t!("下一个要你的"))),
            )
            .child(
                button("todos-toggle", t!("待办 {todos}", todos))
                    .aria_label(if todos_open {
                        t!("收起待办")
                    } else {
                        t!("展开待办")
                    })
                    .flex_shrink_0()
                    .h(px(T::ICON_HEIGHT + T::S4))
                    .px(px(T::S6))
                    .border_0()
                    .text_size(px(T::CHIP_SIZE))
                    .text_color(T::color(if todos_open {
                        T::primary()
                    } else {
                        T::secondary()
                    }))
                    .when(todos_open, |d| d.bg(T::color(T::raised())))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tasks.todos_open = !this.tasks.todos_open;
                        cx.notify();
                    })),
            )
            .child(
                icon("sidebar-foot-view", "icons/sliders.svg", t!("选择视图"))
                    .when(view_open, |d| d.bg(T::color(T::button_hover())))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                            this.sidebar.view_menu = match this.sidebar.view_menu {
                                Some(_) => None,
                                None => Some(event.position),
                            };
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .child(
                icon(
                    "sidebar-phones",
                    "icons/phone.svg",
                    t!("连接手机或其他电脑"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_phones(cx))),
            )
            .child(
                icon("sidebar-settings", "icons/gear.svg", t!("设置"))
                    .track_focus(&self.regions.settings)
                    .focus_visible(super::super::render::session_keys::focus_ring)
                    .on_click(cx.listener(|this, _, window, cx| this.show_settings(window, cx))),
            )
    }
}

/// Whether this list owns the empty-space note for the picked space. A space on this
/// machine needs this machine's rows on the list: with 本机 folded (or another machine
/// shown alone) the list is empty because it is hidden, not because the space is.
/// A space on another machine shows here only when that machine is shown alone.
fn empty_space_shown(local_filter: bool, local_hidden: bool, machine_scoped: bool) -> bool {
    if local_filter {
        !local_hidden
    } else {
        machine_scoped
    }
}

#[cfg(test)]
mod empty_space_tests {
    use super::empty_space_shown;

    #[test]
    fn folded_local_machine_hides_the_empty_space_note() {
        assert!(empty_space_shown(true, false, false));
        assert!(!empty_space_shown(true, true, false));
        assert!(!empty_space_shown(true, true, true));
        assert!(empty_space_shown(false, true, true));
        assert!(!empty_space_shown(false, false, false));
    }
}
