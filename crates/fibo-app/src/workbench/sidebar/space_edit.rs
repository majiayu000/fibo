//! Renaming, creating and removing spaces.
use super::*;

impl Workbench {
    /// The window owns its sidebar and the peek over the workbench on the right.
    pub(in crate::workbench) fn window_owner<'a>(
        &'a self,
        window: &Window,
        cx: &'a gpui::App,
    ) -> &'a Self {
        if self.hosts.embedded
            && let Some(root) = window.root::<Self>().flatten()
        {
            return root.read(cx);
        }
        self
    }

    pub(crate) fn space_input_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        let window_owner = self.window_owner(window, cx);
        let focused = |f: &Entity<Field>| f.focus_handle(cx).is_focused(window);
        window_owner
            .layout
            .renaming_space
            .as_ref()
            .is_some_and(|(_, f, ..)| focused(f))
            || window_owner
                .layout
                .folder_field
                .as_ref()
                .is_some_and(|picker| focused(&picker.field))
            || self
                .layout
                .folder_field
                .as_ref()
                .is_some_and(|picker| focused(&picker.field))
    }

    pub(in crate::workbench) fn forget_sidebar_controls(
        &mut self,
        host: &str,
        cx: &mut Context<Self>,
    ) {
        let belongs = |t: &SpaceFilter| t.host.as_deref() == Some(host);
        if self.session_menu_host() == Some(host) {
            self.layout.session_menu = None;
        }
        // The row is in this window, but its editor and blur subscription
        // belong to the now unavailable workbench. Drop both before refocusing.
        if let Some(owner) = self.machine_view_by_host(host)
            && owner.update(cx, |w, _| w.layout.renaming_session.take().is_some())
        {
            self.restore_shown_focus(cx);
        }
        if let Some(sessions::CardMenu::Remote(target, _)) = self.overview.card_menu.as_deref()
            && target.menu_owner(self, cx).is_none()
        {
            self.overview.card_menu = None;
        }
        if self
            .layout
            .folder_field
            .as_ref()
            .is_some_and(|f| f.sidebar_host() == Some(host))
        {
            self.layout.folder_field = None;
            self.restore_shown_focus(cx);
        }
        if self.layout.name_after_add.as_ref().is_some_and(belongs) {
            self.layout.name_after_add = None;
        }
        if self
            .layout
            .renaming_space
            .as_ref()
            .is_some_and(|(t, ..)| belongs(t))
        {
            self.layout.renaming_space = None;
            self.restore_shown_focus(cx);
        }
        if self
            .layout
            .space_menu
            .as_ref()
            .is_some_and(|(t, _)| belongs(t))
        {
            self.layout.space_menu = None;
        }
    }

    pub(in crate::workbench) fn rename_space(
        &mut self,
        target: SpaceFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.layout.name_after_add = None;
        self.save_space_name(cx);
        let Some(space) = self
            .sidebar_source(target.host.as_deref(), cx)
            .and_then(|w| w.workspace.spaces.iter().find(|s| s.id == target.id))
        else {
            return;
        };
        let name = space.name.clone();
        let field = cx.new(|cx| {
            let mut f = Field::new(t!("空间名称"), &name, cx)
                .inline()
                .ends_on_click_out();
            f.select_all();
            f
        });
        let events = cx.subscribe(&field, |this, _, event, cx| {
            match event {
                crate::ui::field::FieldEvent::Submit | crate::ui::field::FieldEvent::ClickOut => {
                    this.save_space_name(cx)
                }
                crate::ui::field::FieldEvent::Cancel => this.layout.renaming_space = None,
            }
            this.restore_shown_focus(cx);
            cx.notify();
        });
        let blur = cx.on_blur(&field.focus_handle(cx), window, |this, _, cx| {
            this.save_space_name(cx)
        });
        window.focus(&field.focus_handle(cx), cx);
        self.layout.renaming_space = Some((target, field, name, [events, blur]));
        cx.notify();
    }
    pub(in crate::workbench) fn save_space_name(&mut self, cx: &mut Context<Self>) {
        let Some((target, field, seen, _)) = self.layout.renaming_space.take() else {
            return;
        };
        let name = field.read(cx).text.trim().to_owned();
        if !name.is_empty() && name != seen {
            self.on_sidebar_owner(target.host.as_deref(), cx, |owner, cx| {
                owner.edit(
                    Edit::RenameSpace {
                        id: target.id,
                        seen,
                        name,
                    },
                    cx,
                );
            });
        }
        cx.notify();
    }

    /// The workspace reply draws the actual row. No timer or optimistic list
    /// on the side. A late reply must not take focus back from a later choice.
    pub(in crate::workbench) fn settle_space_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Drop the field, its focus and the outstanding lookup together on navigation.
        self.layout
            .folder_field
            .take_if(|f| f.left_detail(self.nav.task_detail.as_ref()));
        let Some(target) = self.layout.name_after_add.take() else {
            return;
        };
        let Some(owner) = self.sidebar_source(target.host.as_deref(), cx) else {
            return;
        };
        if self.front_remote_route().and_then(|i| self.machine_host(i)) != target.host
            || self.in_front(cx).is_some()
            || self.sidebar.collapsed
            || self.sidebar.space_filter.as_ref() != Some(&target)
            || owner.nav.space != target.id
            || owner.current_page() != nav::Page::Main(nav::Surface::Tab)
            || owner.nav.tab.is_some()
            || owner.search.is_open()
            || owner.settings.is_some()
            || owner.layout.worktree_form.is_some()
            || self.layout.space_menu.is_some()
        {
            return;
        }
        if owner.workspace.spaces.iter().any(|s| s.id == target.id) {
            self.rename_space(target, window, cx);
        } else if owner.store.busy() {
            self.layout.name_after_add = Some(target);
        }
    }
    /// All plus buttons create first. Esc cancels only the inline rename.
    pub(in crate::workbench) fn new_space_on(
        &mut self,
        host: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.layout.space_menu = None;
        self.create_and_open_space(host, None, cx);
    }

    fn create_and_open_space(
        &mut self,
        host: Option<String>,
        directory: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let rename = directory.is_none();
        let id = id();
        let Some(()) = self.on_sidebar_owner(host.as_deref(), cx, |owner, cx| {
            let (name, cwd) = match directory {
                Some(dir) => {
                    let cwd = dir.to_string_lossy().into_owned();
                    let name = dir
                        .file_name()
                        .map_or_else(|| cwd.clone(), |n| n.to_string_lossy().into_owned());
                    (name, cwd)
                }
                None => (
                    super::sidebar_spaces::new_space_name(&owner.workspace.spaces),
                    String::new(),
                ),
            };
            owner.edit(
                Edit::AddSpace(Space {
                    id: id.clone(),
                    name,
                    cwd,
                }),
                cx,
            );
            owner.open_space_tab(&id, cx);
        }) else {
            return;
        };
        let target = SpaceFilter { host, id };
        self.close_peek(cx);
        if let Some(host) = &target.host {
            self.draw_host(host.clone(), cx);
        } else {
            self.set_machine_scope(None);
        }
        self.sidebar.space_filter = Some(target.clone());
        self.layout.name_after_add = rename.then_some(target);
        cx.notify();
    }
    /// The picker passes the pinned path it opened on, even if the window has refreshed.
    pub(in crate::workbench) fn set_space_dir(
        &mut self,
        id: &str,
        seen: String,
        cwd: String,
        cx: &mut Context<Self>,
    ) {
        self.space_dir_chosen(id, &seen, &cwd);
        self.edit(
            Edit::SetSpaceDir {
                id: id.into(),
                seen,
                cwd,
            },
            cx,
        );
    }
    /// Asks macOS for a folder: for `target` it becomes that space's directory; with no
    /// target it starts a new space named after the folder and shows it, its empty tab
    /// offering an Agent first. 重命名 in its menu changes the name later.
    pub(in crate::workbench) fn choose_space_dir(
        &mut self,
        target: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.layout.space_menu = None;
        // The Finder shows this machine's folders, not the attached one's.
        if self.host.attached() {
            if let Some(id) = target {
                self.choose_space_folder(SpaceFilter::local(id), window, cx);
                return;
            }
            self.error = Some(t!(
                "{host} 上的目录不能在访达里选：在空间的目录列表里选，或在终端里 cd 过去",
                host = self.host.name()
            ));
            cx.notify();
            return;
        }
        let target = if let Some(id) = target {
            let Some(space) = self.workspace.spaces.iter().find(|s| s.id == id) else {
                return;
            };
            Some((id, space.cwd.clone()))
        } else {
            None
        };
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("选择").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, _, cx| {
                if let Some((id, seen)) = target {
                    this.set_space_dir(&id, seen, dir.to_string_lossy().into_owned(), cx);
                } else {
                    this.create_and_open_space(None, Some(dir), cx);
                }
            });
        })
        .detach();
    }
    pub(in crate::workbench) fn can_remove_space(&self, id: &str) -> bool {
        let w = &self.workspace;
        w.shown_spaces().count() > 1
            && w.shown_spaces().any(|s| s.id == id)
            && (w.space_quiet(id) || w.attended_spaces() > 1)
    }

    /// Confirmation belongs to the open menu. The host also guards pending todos.
    pub(in crate::workbench) fn remove_space(
        &mut self,
        target: &SpaceFilter,
        cx: &mut Context<Self>,
    ) {
        if self
            .layout
            .space_menu
            .as_ref()
            .is_none_or(|(open, _)| open != target)
        {
            return;
        }
        let pending = self.layout.space_removing.take();
        let Some(owner) = self
            .sidebar_source(target.host.as_deref(), cx)
            .filter(|owner| owner.can_remove_space(&target.id))
        else {
            return;
        };
        let Some(removal) = pending else {
            self.layout.space_removing = Some(owner.workspace.space_removal(&target.id));
            cx.notify();
            return;
        };
        self.layout.space_menu = None;
        self.on_sidebar_owner(target.host.as_deref(), cx, |owner, cx| {
            owner.edit(Edit::DeleteSpace(removal), cx)
        });
        cx.notify();
    }

    pub(in crate::workbench) fn forget_space_filter(&mut self, target: &SpaceFilter) {
        if self.sidebar.space_filter.as_ref() == Some(target) {
            self.sidebar.space_filter = None;
        }
        if self.overview.filter_space.as_ref() == Some(target) {
            self.overview.filter_space = None;
        }
    }

    /// A refused deletion keeps both the current tab and its filters. A space
    /// just added in this window may still be missing from both snapshots.
    pub(in crate::workbench) fn follow_removed_spaces(&mut self, old: &[Space]) {
        let w = &self.workspace;
        if old == w.spaces.as_slice() {
            return;
        }
        let gone =
            |id: &str| !w.spaces.iter().any(|s| s.id == id) && old.iter().any(|s| s.id == id);
        if self.sidebar.filtered_space(None).is_some_and(gone) {
            self.sidebar.space_filter = None;
        }
        if self.overview.local_space().is_some_and(gone) {
            self.overview.filter_space = None;
        }
        if gone(&self.nav.space) {
            let next = w
                .shown_spaces()
                .find(|s| !w.space_quiet(&s.id))
                .map(|s| s.id.clone());
            if let Some(id) = next {
                self.select_space(&id);
                let front = self.nav.tab.clone();
                self.resuming.held = front.filter(|id| holds_lost(&self.workspace, id));
            }
        }
    }

    /// The window owns the filters even when another machine owns the space.
    pub(in crate::workbench) fn follow_remote_space_filters(&mut self, host: &str, w: &Workspace) {
        let gone = |f: &mut SpaceFilter| {
            f.host.as_deref() == Some(host)
                && (w.space_quiet(&f.id) || !w.spaces.iter().any(|s| s.id == f.id))
        };
        self.overview.filter_space.take_if(gone);
        self.sidebar.space_filter.take_if(gone);
    }
}
