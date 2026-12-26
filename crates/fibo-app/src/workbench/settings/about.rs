//! 设置 › 关于: the version and where Fibo keeps its data.
use super::*;

/// Only a local workspace has a runtime directory the window can reveal.
pub(super) enum Runtime<'a> {
    Here(Option<&'a Path>),
    There(&'a str),
}

impl SettingsView {
    pub(super) fn runtime(&self) -> Runtime<'_> {
        // Use the owner pinned when the panel opened. A disconnected forward
        // must not turn its local socket directory into a workspace directory.
        match &self.plugin_owner {
            Some(owner) => Runtime::There(&owner.name),
            None => Runtime::Here(self.socket_dir.as_deref()),
        }
    }
    pub(super) fn path_row(
        &self,
        first: bool,
        title: &'static str,
        path: Option<PathBuf>,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let shown = path
            .as_ref()
            .map_or_else(|| t!("未知").into(), |p| tilde(&p.display().to_string()));
        let control = secondary(
            format!("reveal-{title}"),
            crate::ui::words::local(t!("在访达中显示")),
        )
        .when(path.is_none(), |b| b.opacity(0.5))
        .on_click(cx.listener(move |_, _, _, cx| {
            let Some(path) = &path else {
                return;
            };
            // A file is selected in its folder; a folder opens itself.
            if path.is_file() {
                cx.reveal_path(path);
            } else {
                cx.open_with_system(path);
            }
        }));
        self.file_row(first, title, shown, None, control, cx)
    }
    /// A file Fibo uses: its title, the path in mono below it, then an optional note,
    /// in the error colour when `alarm`.
    pub(super) fn file_row(
        &self,
        first: bool,
        title: impl Into<gpui::SharedString>,
        shown: String,
        note: Option<(String, bool)>,
        control: impl IntoElement,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        div()
            .px(px(T::S16))
            .py(px(T::S12))
            .flex()
            .items_center()
            .gap(px(T::S16))
            .when(!first, |d| {
                d.border_t(px(T::BORDER_WIDTH))
                    .border_color(T::color(T::border()))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(T::S2))
                    .child(
                        div()
                            .text_size(px(T::BODY_SIZE))
                            .text_color(T::color(T::primary()))
                            .child(title.into()),
                    )
                    .child(
                        div()
                            .truncate()
                            .font(T::mono(cx))
                            .text_size(px(T::META))
                            .text_color(T::color(T::secondary()))
                            .child(shown),
                    )
                    .when_some(note, |d, (note, alarm)| {
                        d.child(label(note).when(alarm, |l| l.text_color(Tone::Danger.ink())))
                    }),
            )
            .child(control)
            .into_any_element()
    }
    pub(super) fn about_page(&self, cx: &Context<Self>) -> gpui::Div {
        let mut page = div().flex().flex_col();
        if self.shows(Page::About, t!("版本"), cx) {
            page = page.child(
                card().mt(px(T::S20)).child(
                    div()
                        .p(px(T::S20))
                        .flex()
                        .items_center()
                        .gap(px(T::S16))
                        .child(
                            gpui::img(cx.global::<Chosen>().icon.title_image())
                                .size(px(ICON_PREVIEW + T::S12)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(T::S4))
                                .child(
                                    div()
                                        .text_size(px(T::TITLE))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(T::color(T::primary()))
                                        .child("Fibo"),
                                )
                                .child(label(t!(
                                    "版本 {version} · Agent 工作台",
                                    version = env!("CARGO_PKG_VERSION")
                                )))
                                .child(label(t!("别再丢掉 Codex 与 Claude Code 里的工作。"))),
                        ),
                ),
            );
        }
        let config = crate::ui::status_colors::config_dir();
        let mut data = Vec::new();
        if self.shows(Page::About, t!("运行数据"), cx) {
            let title = t!("运行数据");
            data.push(match self.runtime() {
                Runtime::Here(dir) => self.path_row(true, title, dir.map(Path::to_owned), cx),
                Runtime::There(host) => self
                    .row(
                        true,
                        title,
                        &t!(
                            "运行数据保存在「{host}」上，本机无法直接打开。请在那台电脑上查看。",
                            host
                        ),
                        div(),
                    )
                    .into_any_element(),
            });
        }
        if self.shows(Page::About, t!("偏好文件"), cx) {
            data.push(self.path_row(data.is_empty(), t!("偏好文件"), config.clone(), cx));
        }
        let updates = self.update_rows(cx);
        page.child(self.cards(vec![(t!("更新"), updates), (t!("数据与偏好"), data)]))
            .child(div().pt(px(T::S12)).px(px(T::S4)).child(label(t!(
                "工作区设置随数据库保存；外观、终端文字与快捷键存在偏好文件夹，只属于这台电脑。"
            ))))
    }
}

#[cfg(all(test, debug_assertions, feature = "visual-test"))]
mod tests {
    use super::*;

    fn panel(socket: &Path, cx: &mut gpui::VisualTestContext) -> Entity<SettingsView> {
        cx.update(|window, cx| {
            let workbench = cx.new(|cx| {
                let (tx, _) = futures::channel::mpsc::unbounded();
                Workbench::initial(
                    crate::attach::Host::of(socket),
                    Store::new(socket.to_owned(), tx),
                    Workspace::default(),
                    Nav::default(),
                    Search::new(window, cx),
                    cx,
                )
            });
            workbench.update(cx, |w, cx| {
                w.open_settings(window, cx);
                w.settings.clone().unwrap()
            })
        })
    }

    #[gpui::test]
    fn runtime_and_activity_log_never_reveal_a_forward(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let root = std::env::temp_dir().join(id());
        let custom = root.join("custom");
        let local = panel(&custom.join("workbench.sock"), cx);
        local.read_with(cx, |v, _| {
            assert!(matches!(v.runtime(), Runtime::Here(Some(dir)) if dir == custom));
        });
        let socket = root.join("m/forward/workbench.sock");
        let far = crate::attach::as_far(&socket, || panel(&socket, cx));
        // The forward is gone. Its socket directory is still local, its files are not.
        far.read_with(cx, |v, _| {
            assert!(matches!(v.runtime(), Runtime::There("far")));
        });
    }
}
