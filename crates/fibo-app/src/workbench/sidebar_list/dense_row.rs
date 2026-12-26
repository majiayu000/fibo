use super::*;

impl Workbench {
    /// Questions waiting in a row: how many the agent asked at once, at least one.
    fn asked(&self, s: &AgentSession) -> usize {
        self.workspace
            .content
            .get(&s.id)
            .map_or(1, |c| {
                c.waiting.lines().filter(|l| !l.trim().is_empty()).count()
            })
            .max(1)
    }
    /// A row in the 状态 / 目录 presets (and plugin presets beside them), after
    /// sidebar-density.html: the CLI's mark, the title in the system font, then the
    /// running turn's clock or a short age (`4m`, `2h`) and the state symbol, both
    /// monospace. The second line comes for what needs you, what runs, and the selected row.
    pub(in crate::workbench) fn dense_row(
        &self,
        there: Option<&crate::workbench::sidebar_machines::MachineRow>,
        (session, g, attention): Listed,
        current: Option<&str>,
        detail: Option<RowDetail>,
        end: End,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        use crate::ui::status_colors as seen;
        let from = there.map_or(self, |r| r.from);
        let selected = there.map_or(current == Some(session.id.as_str()), |r| r.shown);
        let dropped = there.is_some_and(|r| r.dropped());
        let mono = T::mono(cx).family;
        // Every row and tab shows its CLI's mark, in its own color (v3 mock).
        let marks = true;
        let title = match from
            .layout
            .renaming_session
            .as_ref()
            .filter(|(id, ..)| id == &session.id)
        {
            Some((_, field, _)) => div().flex_1().min_w_0().child(field.clone()),
            None => from.session_title_cell(
                session,
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(T::UI_FONT)
                    .text_size(px(T::SMALL))
                    .text_color(if attention || selected {
                        T::color(T::primary())
                    } else {
                        T::color(seen::seen_title())
                    }),
            ),
        };
        let time = match end {
            End::Text(text) => text,
            End::Nothing => String::new(),
            // Only a running turn ticks; a stopped, waking or closed row shows its age.
            End::State if dropped => t!("断开").to_owned(),
            End::State => match from.turn_started(session).filter(|_| g == Status::Running) {
                Some(at) => {
                    self.tick_turn(cx);
                    super::super::layout::turn_clock(now().saturating_sub(at))
                }
                None => short_ago(from.session_updated(session), now()),
            },
        };
        // A finished turn not seen yet is a filled green dot; once seen it keeps
        // 等你验收's ring and its green.
        let state = || {
            div()
                .w(px(T::S12))
                .flex_shrink_0()
                .flex()
                .justify_center()
                .font_family(mono.clone())
                .font_weight(gpui::FontWeight::BOLD)
                .text_size(px(T::SMALL))
                .child(self.session_mark(
                    g,
                    attention,
                    crate::workbench::redraw::Layer::Sidebar,
                    cx,
                ))
        };
        let row = div()
            .id(gpui::SharedString::from(match there {
                Some(r) => format!("remote-{}-{}", r.index, r.key()),
                None => format!("session-{}", session.id),
            }))
            .when(dropped, |d| d.opacity(0.55))
            .map(|row| {
                super::super::render::session_keys::session_control(
                    row, &from.session_title(session), g,
                )
            })
            .px(px(T::S8))
            .py(px(T::S4))
            .flex()
            .flex_col()
            .rounded(px(T::CONTROL_RADIUS))
            .cursor_pointer()
            .when(selected, |d| d.bg(T::color(T::raised())))
            .hover(|s| s.bg(T::color(T::raised())))
            .when(there.is_none() && self.peek_home(&session.id), |d| {
                d.relative().child(super::super::peek::peek_home_outline())
            })
            .when(there.is_none() && self.marking(&session.id), |d| {
                d.relative().child(super::super::complete::spot(
                    &self.layout.spots,
                    session.id.clone(),
                    (T::S8, T::S4),
                    |s| &mut s.rows,
                ))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(T::S8))
                    .when(marks, |d| {
                        d.child(super::super::board::agent_mark(
                            session.runtime,
                            T::color(T::muted()),
                        ))
                    })
                    .child(title)
                    .children(from.sidebar_session_branch(
                        session,
                        from.workspace.session_space(session),
                        cx,
                    ))
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(mono.clone())
                            .font_features(T::tabular())
                            .text_size(px(T::CHIP_SIZE))
                            .text_color(T::color(T::muted()))
                            .child(time),
                    )
                    .child(state()),
            )
            .when_some(detail, |d, detail| {
                // A second line that opens with the state word shows that word in its ink;
                // a question is in 等你回答's ink throughout, with how many it asks.
                let asks = matches!(&detail, RowDetail::Text(text) if text.starts_with(fibo_core::i18n::say(ASKS)));
                let (state, rest) = match detail {
                    RowDetail::Text(text) if text.starts_with(g.label()) => (
                        Some(g.label()),
                        RowDetail::Text(text[g.label().len()..].to_owned()),
                    ),
                    _ => (None, detail),
                };
                // What the turn changed leads, as the v3 rows have it: +128 −14.
                let lines = from
                    .workspace
                    .content
                    .get(&session.id)
                    .map(|c| c.turn_lines())
                    .filter(|(a, r)| a + r > 0 && !asks);
                d.child(
                    div()
                        .when(marks, |d| d.pl(px(T::BOARD_MARK + T::S8)))
                        .flex()
                        .items_center()
                        .gap(px(T::S4))
                        .min_w_0()
                        .font_family(T::UI_FONT)
                        .text_size(px(T::CHIP_SIZE))
                        .text_color(if asks {
                            g.colors().1
                        } else {
                            T::color(T::secondary())
                        })
                        .when_some(lines, |d, lines| {
                            d.child(super::super::layout::line_counts(lines))
                                .child(div().text_color(T::color(T::muted())).child("·"))
                        })
                        .when_some(state, |d, word| {
                            d.child(div().flex_shrink_0().text_color(g.colors().1).child(word))
                        })
                        .child(rest.render(div().flex_1().min_w_0(), there.is_none() && !from.host.attached()))
                        .when(asks && attention, |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .size(px(T::S14))
                                    .rounded_full()
                                    .bg(g.colors().0)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(T::color(T::terminal_bg()))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(from.asked(session).to_string()),
                            )
                        }),
                )
            })
            // The hover card would cover the right-click menu.
            .when(self.layout.session_menu.is_none(), |d| {
                if let Some(tip) = there.and_then(|r| self.there_tip(r)) {
                    return d.tooltip(super::super::diagnostics::tip_lines(tip));
                }
                d.tooltip(from.session_hover_tip(
                    session, from.session_tip(session), cx.entity().downgrade(), cx,
                ))
            });
        self.session_interactions(row, there, session, None, cx)
    }
}
