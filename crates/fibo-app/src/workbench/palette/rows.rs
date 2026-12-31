//! One result row in the palette list, and the 「再显示」 row under a group.
use super::*;

// Sessions started together can share the time prefix of their CLI IDs.
fn branch_key(id: &str) -> &str {
    let start = id.char_indices().rev().nth(7).map_or(0, |(at, _)| at);
    &id[start..]
}

#[test]
fn branch_key_distinguishes_sessions_started_together() {
    assert_eq!(
        branch_key("01abcdef-1234-5678-1234-000011112222"),
        "11112222"
    );
    assert_eq!(
        branch_key("01abcdef-1234-5678-1234-000033334444"),
        "33334444"
    );
    assert_eq!(branch_key("short"), "short");
}

impl Workbench {
    /// The pointer moved over `row`: it is the selected one. Every move, not only entering
    /// it: on the real window an enter alone left the selection on the first session while
    /// the pointer went down the list (12-01 recording, after a click outside and ⌘P), and
    /// rows that reorder under a resting pointer need the next move to count.
    pub(super) fn point_at_row(&mut self, row: usize, cx: &mut Context<Self>) {
        self.search.picked = true;
        if self.search.index != row {
            self.search.index = row;
            cx.notify();
        }
    }
    pub(super) fn hit_row(
        &self,
        hit: &Hit,
        heading: Option<(&'static str, &str)>,
        row: usize,
        selected: bool,
        query: &str,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        // Lead icon, title, second line, status at the right, and the time column.
        let mut status: Option<Status> = None;
        let (lead, title, sub, right, when): (gpui::AnyElement, String, String, String, String) =
            match hit {
                Hit::NewSession => {
                    let key = crate::keymap::current(cx)
                        .chords(crate::keymap::Action::NewTab)
                        .first()
                        .map(|c| c.display())
                        .unwrap_or_default();
                    (
                        glyph(not_ui!("＋")),
                        t!("在当前空间新建会话").into(),
                        String::new(),
                        String::new(),
                        key,
                    )
                }
                Hit::NewWorktree => (
                    glyph(not_ui!("＋")),
                    t!("在新 worktree 里新建终端").into(),
                    if cx.global::<worktree_form::AutoName>().0 {
                        t!("自动命名并创建工作树，按 Shift + Enter 可修改")
                    } else {
                        t!("选择起始分支，命名新工作树")
                    }
                    .into(),
                    String::new(),
                    String::new(),
                ),
                Hit::NextWaiting(len) => (
                    glyph("→"),
                    t!("跳到下一个等你的会话").into(),
                    String::new(),
                    t!("{len} 个", len),
                    String::new(),
                ),
                Hit::More { section, hidden } => {
                    let quotes = *section == t!("聊天正文");
                    return self
                        .more_row(row, selected, (*hidden).min(MORE_STEP), quotes, hit, cx)
                        .into_any_element();
                }
                Hit::Machine(index) => (
                    glyph("◌"),
                    self.machine_hit_title(*index),
                    String::new(),
                    String::new(),
                    String::new(),
                ),
                Hit::Space(id) => (
                    glyph("◌"),
                    self.space_hit_title(id),
                    String::new(),
                    String::new(),
                    String::new(),
                ),
                Hit::View { id, active } => {
                    let name = fibo_core::i18n::say(&presets::find(id).name).to_owned();
                    (
                        glyph("▤"),
                        t!("左栏视图：{name}", name),
                        String::new(),
                        if *active {
                            t!("正在用").into()
                        } else {
                            String::new()
                        },
                        String::new(),
                    )
                }
                Hit::Command(action) => {
                    let (title, keys) = self.command_row(*action, cx);
                    (glyph("⌘"), title, String::new(), String::new(), keys)
                }
                Hit::Settings(page) => (
                    glyph("⚙"),
                    t!("设置 › {page}", page = page.label()),
                    String::new(),
                    String::new(),
                    String::new(),
                ),
                Hit::Diagnostics => (
                    glyph("◔"),
                    t!("本机诊断").into(),
                    t!("看谁在占 CPU / GPU / 内存").into(),
                    String::new(),
                    String::new(),
                ),
                Hit::Hooks => (
                    glyph("↯"),
                    "Agent Hook".into(),
                    t!("安装或卸载 Agent 的 Hook").into(),
                    String::new(),
                    String::new(),
                ),
                Hit::Action(i) => {
                    let action = fibo_core::action::all().get(*i);
                    (
                        glyph("▸"),
                        action.map(|a| a.title.clone()).unwrap_or_default(),
                        String::new(),
                        action
                            .map(|a| match a.run {
                                fibo_core::action::Run::Split => t!("在旁边分屏执行"),
                                fibo_core::action::Run::Tab => t!("在新标签执行"),
                                fibo_core::action::Run::Paste => t!("放进输入行，你按回车"),
                            })
                            .unwrap_or_default()
                            .into(),
                        String::new(),
                    )
                }
                Hit::Task(id) => {
                    let task = self.workspace.tasks.iter().find(|t| &t.id == id);
                    (
                        task_icon().into_any_element(),
                        task.map(|t| t.title.clone()).unwrap_or_default(),
                        String::new(),
                        task.map(|t| {
                            t!(
                                "{executable} · {len} 条验收",
                                executable = self.host.agent_executable(t.agent),
                                len = t.acceptance.len()
                            )
                        })
                        .unwrap_or_default(),
                        task.and_then(|t| self.space_name(&t.space))
                            .unwrap_or_default(),
                    )
                }
                Hit::RemoteMessage { host, hit, .. } => (
                    glyph("“"),
                    excerpt(&hit.text, query, EXCERPT),
                    self.remote_message_sub(host, hit, cx),
                    String::new(),
                    ago(hit.position.at.max(0) as u64, now()),
                ),
                Hit::Session { id, .. }
                | Hit::Message(MessageMatch {
                    position: MessagePosition { session: id, .. },
                    ..
                }) => {
                    let Some(s) = self.workspace.agent_sessions.iter().find(|s| &s.id == id) else {
                        return div().into_any_element();
                    };
                    let (group, _) = session_status(&self.workspace, &self.attention.unseen, s);
                    status = Some(group);
                    let when = ago(self.workspace.session_updated(s), now());
                    match hit {
                        Hit::Message(hit) => (
                            glyph("“"),
                            excerpt(&hit.text, query, EXCERPT),
                            format!(
                                "{} · {}",
                                if hit.user {
                                    t!("你")
                                } else {
                                    t!("Agent 回复")
                                },
                                self.session_title(s)
                            ),
                            group.label().into(),
                            ago(hit.position.at.max(0) as u64, now()),
                        ),
                        _ => {
                            let place = (self.workspace.session_space(s))
                                .and_then(|space| self.space_name(space))
                                .unwrap_or_else(|| home_relative(&self.host, &s.cwd));
                            let sub = if self.search.branch_parent.is_some() {
                                let key = branch_key(&s.cli_session_id);
                                format!(
                                    "{key} · {place} · {}",
                                    self.host.agent_executable(s.runtime)
                                )
                            } else {
                                format!("{place} · {}", self.host.agent_executable(s.runtime))
                            };
                            (
                                glyph("❯"),
                                self.session_title(s),
                                sub,
                                group.label().into(),
                                when,
                            )
                        }
                    }
                }
            };
        let two_lines =
            (!query.is_empty() || self.search.branch_parent.is_some()) && !sub.is_empty();
        let open = hit.clone();
        let text = if two_lines {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .text_color(T::color(T::primary()))
                        .child(highlighted(&title, query)),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(T::META))
                        .text_color(T::color(T::muted()))
                        .child(sub),
                )
        } else {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(T::color(T::primary()))
                .child(highlighted(&title, query))
        };
        let line = div()
            .id(gpui::SharedString::from(format!("search-hit-{row}")))
            .mx(px(T::S6))
            .px(px(T::S10))
            .min_h(px(if two_lines {
                T::PALETTE_ROW_TWO
            } else {
                T::PALETTE_ROW
            }))
            .flex()
            .gap(px(T::S10))
            .items_center()
            .rounded(px(T::CONTROL_RADIUS))
            .cursor_pointer()
            .when(selected, |d| d.bg(T::color(T::palette_row())))
            .on_mouse_move(cx.listener(move |this, _, _, cx| this.point_at_row(row, cx)))
            .on_click(
                cx.listener(move |this, _, window, cx| this.open_hit(open.clone(), window, cx)),
            )
            .child(
                div()
                    .w(px(T::PALETTE_ICON))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .child(lead),
            )
            .child(text)
            .when(!right.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(T::S4))
                        .text_size(px(T::META))
                        .text_color(T::color(T::secondary()))
                        .when_some(status, |d, g| d.child(dot(g)))
                        .child(right),
                )
            })
            .child(
                div()
                    .w(px(T::PALETTE_WHEN))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .truncate()
                    .text_size(px(T::META))
                    .text_color(T::color(T::muted()))
                    .font_features(T::tabular())
                    .map(|d| match hit {
                        Hit::NewSession if !when.is_empty() => d.child(kbd(when)),
                        _ => d.child(when),
                    }),
            );
        div()
            .flex()
            .flex_col()
            .when_some(heading, |d, (heading, note)| {
                d.child(section_heading(heading, note))
            })
            .child(line)
            .into_any_element()
    }
    fn more_row(
        &self,
        row: usize,
        selected: bool,
        next: usize,
        quotes: bool,
        hit: &Hit,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let open = hit.clone();
        div()
            .id(gpui::SharedString::from(format!("search-hit-{row}")))
            .mx(px(T::S6))
            .mt(px(T::S2))
            .h(px(T::PALETTE_MORE))
            .pl(px(T::S10 + T::PALETTE_ICON + T::S10))
            .flex()
            .items_center()
            .rounded(px(T::CONTROL_RADIUS))
            .text_size(px(T::SMALL))
            .text_color(T::color(T::link()))
            .font_features(T::tabular())
            .cursor_pointer()
            .when(selected, |d| d.bg(T::color(T::palette_row())))
            .on_mouse_move(cx.listener(move |this, _, _, cx| this.point_at_row(row, cx)))
            .on_click(
                cx.listener(move |this, _, window, cx| this.open_hit(open.clone(), window, cx)),
            )
            .child(if quotes {
                t!("再显示 {next} 条 ↓", next)
            } else {
                t!("再显示 {next} 个 ↓", next)
            })
    }
}
