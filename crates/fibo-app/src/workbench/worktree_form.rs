//! The strip and command palette share a single, host-backed worktree picker.
use super::*;
use crate::host::store::WorktreeStart;
use crate::ui::field::FieldEvent;

/// Shared by the windows on this computer, including windows showing a remote host.
pub(super) struct AutoName(pub(super) bool);
impl gpui::Global for AutoName {}
impl Default for AutoName {
    fn default() -> Self {
        Self(
            Self::path()
                .and_then(|path| std::fs::read_to_string(path).ok())
                .is_some_and(|s| s.trim() == "on"),
        )
    }
}

impl AutoName {
    fn path() -> Option<PathBuf> {
        crate::ui::status_colors::config_dir().map(|dir| dir.join("worktree-auto-name"))
    }

    fn save(on: bool, cx: &mut gpui::App) -> Result<(), String> {
        let path = Self::path().ok_or(t!("找不到配置目录"))?;
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| fibo_platform::fs::write_atomic(&path, if on { b"on" } else { b"off" }))
            .map_err(|e| t!("无法保存 {path}：{e}", path = path.display(), e))?;
        cx.set_global(Self(on));
        cx.refresh_windows();
        Ok(())
    }
}

pub(super) struct Form {
    auto_name: bool,
    from: String,
    field: Entity<Field>,
    _events: [gpui::Subscription; 2],
    fallback: String,
    folder: String,
    branches: Vec<String>,
    base: Option<String>,
    expanded: bool,
}

impl Form {
    fn name(&self, cx: &gpui::App) -> String {
        let input = self.field.read(cx).text.trim();
        if input.is_empty() {
            self.fallback.clone()
        } else {
            fibo_core::new_worktree::name(input)
        }
    }
}

impl Workbench {
    pub(crate) fn new_worktree(
        &mut self,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if cx.global::<AutoName>().0 && !shift {
            self.open_worktree_tab(cx);
        } else {
            self.show_worktree_form(window, cx);
        }
    }

    pub(crate) fn show_worktree_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.workspace.space_start_dir(&self.nav.space).to_owned();
        let fallback = fibo_core::new_worktree::random_name();
        let field = cx.new(|cx| {
            Field::new(t!("工作树名称（选填）"), "", cx)
                .compact()
                .placeholder(&t!("留空将自动命名为 {name}", name = &fallback))
        });
        let events = cx.subscribe(&field, |this, _, event, cx| match event {
            FieldEvent::Submit => this.create_worktree(cx),
            FieldEvent::Cancel | FieldEvent::ClickOut => this.dismiss_worktree(cx),
        });
        let changed = cx.observe(&field, |_, _, cx| cx.notify());
        self.nav.pending_focus = false;
        window.focus(&field.focus_handle(cx), cx);
        self.layout.worktree_form = Some(Form {
            auto_name: cx.global::<AutoName>().0,
            from: from.clone(),
            field: field.clone(),
            _events: [events, changed],
            fallback,
            folder: String::new(),
            branches: vec![],
            base: None,
            expanded: false,
        });
        cx.notify();
        let job = cx.background_spawn(self.store.send(Request::WorktreeOptions { from }));
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(form) = this
                    .layout
                    .worktree_form
                    .as_mut()
                    .filter(|f| f.field == field)
                else {
                    return;
                };
                match result {
                    Ok(Reply::WorktreeOptions { folder, branches }) => {
                        form.folder = folder;
                        form.branches = branches;
                        cx.notify();
                    }
                    other => {
                        this.error = Some(match other {
                            Err(e) => crate::host::store::worktree_refusal(e).to_string(),
                            Ok(reply) => format!("unexpected reply: {reply:?}"),
                        });
                        this.dismiss_worktree(cx);
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn dismiss_worktree(&mut self, cx: &mut Context<Self>) {
        self.layout.worktree_form = None;
        self.nav.pending_focus = true;
        cx.notify();
    }

    fn create_worktree(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.layout.worktree_form else {
            return;
        };
        if form.folder.is_empty() || self.store.busy() {
            return;
        }
        if form.from != self.workspace.space_start_dir(&self.nav.space) {
            self.error = Some(t!("空间已切换，请重新选择工作树").into());
            self.dismiss_worktree(cx);
            return;
        }
        let auto_name = form.auto_name;
        let start = WorktreeStart {
            name: form.name(cx),
            base: form.base.clone(),
        };
        self.dismiss_worktree(cx);
        self.launch_in_slot(
            Launch {
                worktree: Some(start),
                ..Default::default()
            },
            cx,
        );
        if auto_name != cx.global::<AutoName>().0
            && let Err(e) = AutoName::save(auto_name, cx)
        {
            self.error = Some(e);
            cx.notify();
        }
    }

    pub(super) fn worktree_dialog(&self, form: &Form, cx: &Context<Self>) -> gpui::Div {
        let name = form.name(cx);
        let current = self
            .git_branch(&form.from, cx)
            .unwrap_or_else(|| "HEAD".into());
        let head = format!("HEAD · {current}");
        let selected = form.base.as_ref().unwrap_or(&head);
        let ready = !form.folder.is_empty() && !self.store.busy();
        let auto = super::hooks::tick_box(
            "wt-auto-name",
            form.auto_name,
            t!("下次自动命名，直接从当前 HEAD 创建").into(),
        )
        .on_click(cx.listener(|this, _, window, cx| {
            if let Some(form) = &mut this.layout.worktree_form {
                form.auto_name = !form.auto_name;
                window.focus(&form.field.focus_handle(cx), cx);
                cx.notify();
            }
        }));
        #[cfg(feature = "visual-test")]
        let auto = auto.relative().child(
            gpui::canvas(
                |_, _, _| (),
                |bounds, _, _, _| AUTO_BOX.set(Some(bounds.center())),
            )
            .absolute()
            .size_full(),
        );
        let mut panel = div()
            .id("worktree-dialog")
            .w(px(T::TAB_TIP_WIDTH))
            .max_w_full()
            .p(px(T::S16))
            .flex()
            .flex_col()
            .gap(px(T::S12))
            .bg(T::color(T::raised()))
            .text_color(T::color(T::primary()))
            .border(px(T::BORDER_WIDTH))
            .border_color(T::color(T::control()))
            .rounded(px(T::CARD_RADIUS))
            .shadow_lg()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(T::S8))
                    .text_size(px(T::PANEL_VALUE))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(
                        gpui::svg()
                            .path("icons/worktree.svg")
                            .size(px(T::ICON_GLYPH))
                            .text_color(T::color(T::link())),
                    )
                    .child(t!("新建工作树")),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(T::S6))
                    .child(label(t!("工作树名称（选填）")))
                    .child(form.field.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(T::S8))
                    .child(label(t!("起始分支")).flex_shrink_0())
                    .child(
                        base_button("worktree-base", format!("{selected}  ▾"), false)
                            .min_w_0()
                            .truncate()
                            .bg(T::color(T::button_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(form) = &mut this.layout.worktree_form {
                                    form.expanded = !form.expanded;
                                    cx.notify();
                                }
                            })),
                    ),
            );
        if form.expanded {
            let rows = std::iter::once(None)
                .chain(form.branches.iter().map(Some))
                .enumerate()
                .map(|(i, branch)| {
                    let item = branch.cloned();
                    base_button(("wt-branch", i), branch.unwrap_or(&head).clone(), true)
                        .w_full()
                        .justify_start()
                        .truncate()
                        .flex_shrink_0()
                        .when(item == form.base, |d| d.text_color(T::color(T::link())))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(form) = &mut this.layout.worktree_form {
                                form.base = item.clone();
                                form.expanded = false;
                                window.focus(&form.field.focus_handle(cx), cx);
                                cx.notify();
                            }
                        }))
                });
            panel = panel.child(
                div()
                    .id("wt-branches")
                    .flex()
                    .flex_col()
                    .max_h(px(T::ROW * 5.))
                    .overflow_y_scroll()
                    .children(rows),
            );
        }
        let preview = if form.folder.is_empty() {
            t!("正在读取分支…").to_string()
        } else {
            let sep = if form.folder.contains('\\') {
                '\\'
            } else {
                '/'
            };
            format!("{}{sep}{name}", form.folder)
        };
        panel = panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(T::S4))
                    .child(label(format!("fibo/{name}")).text_color(T::color(T::link())))
                    .child(label(preview).whitespace_normal())
                    .child(label(t!("重名时自动添加序号"))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(auto)
                    .when(form.auto_name, |d| {
                        d.child(label(t!("按住 Shift 点击工作树按钮，可改名或关闭自动命名")))
                    }),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(T::S8))
                    .child(
                        button("wt-cancel", t!("取消"))
                            .on_click(cx.listener(|this, _, _, cx| this.dismiss_worktree(cx))),
                    )
                    .child(
                        forms::solid(button("wt-create", t!("创建工作树")))
                            .when(!ready, |d| d.opacity(T::DISABLED_OPACITY).cursor_default())
                            .when(ready, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| this.create_worktree(cx)))
                            }),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| this.dismiss_worktree(cx)),
            )
            .child(panel)
    }
}

fn base_button(
    id: impl Into<gpui::ElementId>,
    text: String,
    _row: bool,
) -> gpui::Stateful<gpui::Div> {
    let button = button(id, text.clone());
    #[cfg(feature = "visual-test")]
    let button = button.when(!_row || text == "release/one", |b| {
        b.relative().child(
            gpui::canvas(
                |_, _, _| (),
                |bounds, _, _, _| BASE_BUTTON.set(Some(bounds.center())),
            )
            .absolute()
            .size_full(),
        )
    });
    button
}

#[cfg(feature = "visual-test")]
thread_local! {
    static AUTO_BOX: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>> = const { std::cell::Cell::new(None) };
    static BASE_BUTTON: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>> = const { std::cell::Cell::new(None) };
}
#[cfg(feature = "visual-test")]
impl Workbench {
    pub fn visual_auto_box() -> Option<gpui::Point<gpui::Pixels>> {
        AUTO_BOX.take()
    }
    pub fn visual_base_button() -> Option<gpui::Point<gpui::Pixels>> {
        BASE_BUTTON.take()
    }
    pub fn visual_worktree_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.layout
            .worktree_form
            .as_ref()
            .is_some_and(|form| form.field.focus_handle(cx).is_focused(window))
    }
    pub fn visual_worktree_name(&self, cx: &gpui::App) -> Option<String> {
        self.layout.worktree_form.as_ref().map(|f| f.name(cx))
    }
    pub fn visual_worktree_ready(&mut self, custom: bool, cx: &mut Context<Self>) -> bool {
        let Some(form) = self
            .layout
            .worktree_form
            .as_ref()
            .filter(|f| !f.folder.is_empty())
        else {
            return false;
        };
        if custom {
            form.field.update(cx, |field, cx| {
                field.set_text("Fix Login");
                cx.notify();
            });
        }
        true
    }
}
