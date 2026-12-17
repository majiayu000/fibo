//! A space's right-click menu.
use super::*;

impl Workbench {
    pub(in crate::workbench) fn open_space_menu(
        &mut self,
        target: SpaceFilter,
        position: gpui::Point<gpui::Pixels>,
        switch: bool,
        cx: &mut Context<Self>,
    ) {
        self.layout.space_menu = Some((target, position));
        self.layout.space_switch = switch;
        self.layout.space_removing = false;
        self.layout.space_quieting = false;
        cx.notify();
    }

    pub(in crate::workbench) fn space_menu_on<E: gpui::InteractiveElement + 'static>(
        &self,
        element: E,
        target: SpaceFilter,
        cx: &Context<Self>,
    ) -> E {
        element.on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                this.open_space_menu(target.clone(), event.position, false, cx);
                cx.stop_propagation();
            }),
        )
    }

    /// Read counts and enabled actions from the workbench that will receive edits.
    pub(in crate::workbench) fn space_menu_view(
        &self,
        target: &SpaceFilter,
        position: gpui::Point<gpui::Pixels>,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let owner = self.sidebar_source(target.host.as_deref(), cx)?;
        let id = &target.id;
        let space = owner.workspace.spaces.iter().find(|s| &s.id == id)?;
        let rename = target.clone();
        let folder = target.clone();
        let remove = target.clone();
        let tabs = owner
            .workspace
            .tabs
            .iter()
            .filter(|t| &t.space == id)
            .count();
        let last = !owner.can_remove_space(id);
        // From the dense presets' space line: every space to switch to, and a new one.
        let mut picks = vec![];
        if self.layout.space_switch {
            let facts = self.facts();
            let attended =
                (self.workspace.spaces.iter()).filter(|s| !self.workspace.space_quiet(&s.id));
            for space in attended {
                let pick = space.id.clone();
                let counts = facts.space_counts(&space.id);
                let (count, waiting, errors, group) =
                    (counts.count, counts.waiting, counts.errors, counts.group());
                picks.push(
                    button(
                        gpui::SharedString::from(format!("space-pick-{}", space.id)),
                        "",
                    )
                    .aria_label(space.name.clone())
                    .w_full()
                    .px(px(T::S8))
                    .gap(px(T::S8))
                    .justify_start()
                    .border_0()
                    .when(self.space_active(&space.id), |d| {
                        d.bg(T::color(T::button_hover()))
                    })
                    .child(dot(group))
                    .child(div().min_w_0().truncate().child(space.name.clone()))
                    .when(space_dir_missing(&self.host, space), |d| {
                        d.child(
                            label(t!("目录不在了"))
                                .flex_shrink_0()
                                .text_size(px(T::CHIP_SIZE))
                                .text_color(T::color(T::muted())),
                        )
                    })
                    .child(div().flex_1())
                    .when(waiting > 0, |d| d.child(badge(Status::Waiting, waiting)))
                    .when(errors > 0, |d| d.child(badge(Status::Error, errors)))
                    .child(
                        label(count.to_string())
                            .flex_shrink_0()
                            .text_size(px(T::CHIP_SIZE))
                            .text_color(T::color(T::muted())),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.layout.space_menu = None;
                        this.pick_space(&pick, cx);
                    }))
                    .into_any_element(),
                );
            }
            picks.push(
                button("space-menu-add", t!("＋ 新空间"))
                    .w_full()
                    .justify_start()
                    .border_0()
                    .text_color(T::color(T::link()))
                    .on_click(cx.listener(|this, _, _, cx| this.new_space_on(None, cx)))
                    .into_any_element(),
            );
        }
        let name = &space.name;
        let has_dir = !space.cwd.is_empty();
        let mut entries = picks;
        entries.extend([
            button(
                "space-menu-rename",
                if self.layout.space_switch {
                    t!("重命名「{name}」", name)
                } else {
                    t!("重命名").to_owned()
                },
            )
            .w_full()
            .justify_start()
            .border_0()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.layout.space_menu = None;
                this.rename_space(rename.clone(), window, cx);
            }))
            .into_any_element(),
            button(
                "space-menu-folder",
                if has_dir {
                    t!("更换目录…")
                } else {
                    t!("设置目录…")
                },
            )
            .w_full()
            .justify_start()
            .border_0()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.choose_space_folder(folder.clone(), window, cx);
            }))
            .into_any_element(),
        ]);
        entries.extend(self.space_pin_last_entry(owner, target, space, cx));
        entries.extend([
            self.space_quiet_entry(owner, target, cx),
            // Two presses: the first says what goes with it, the second removes it.
            button(
                "space-menu-remove",
                if !self.layout.space_removing {
                    t!("删除空间").to_owned()
                } else if tabs > 0 {
                    t!("确认删除，并关掉 {tabs} 个标签", tabs)
                } else {
                    t!("确认删除").to_owned()
                },
            )
            .w_full()
            .justify_start()
            .border_0()
            .text_color(Tone::Danger.ink())
            .when(last, |d| d.opacity(0.4))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !last {
                    this.remove_space(&remove, cx);
                }
            }))
            .into_any_element(),
        ]);
        entries.extend(self.space_theme_rows(&owner.space_theme_key(id), cx));
        Some(self.popup(position, entries, cx, |this| this.layout.space_menu = None))
    }
    /// For a space with no folder whose terminals were last somewhere: one press makes
    /// that its folder, so it no longer moves with wherever the last tab closed.
    fn space_pin_last_entry(
        &self,
        owner: &Self,
        target: &SpaceFilter,
        space: &Space,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !space.cwd.is_empty() {
            return None;
        }
        let last = owner.workspace.space_start_dir(&space.id).to_owned();
        if last.is_empty() {
            return None;
        }
        let target = target.clone();
        Some(
            button(
                "space-menu-pin-last",
                t!(
                    "设为空间目录：{dir}",
                    dir = home_relative(&owner.host, &last)
                ),
            )
            .w_full()
            .justify_start()
            .border_0()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.layout.space_menu = None;
                this.on_sidebar_owner(target.host.as_deref(), cx, |w, cx| {
                    w.set_space_dir(&target.id, last.clone(), cx);
                });
                cx.notify();
            }))
            .into_any_element(),
        )
    }
}
