//! 「换目录」 in another computer's workbench here. The Finder shows this machine's folders,
//! so a path there is typed instead: its host lists the folders in what is typed
//! (`ListDirs`), a press picks one, and one not there yet can be made there first
//! (`MakeDir`). Enter never makes a folder: a typo would leave one behind.
use super::*;
use crate::ui::field::{Field, FieldEvent};
use fibo_core::protocol::{Reply, Request, rpc};
use std::time::Duration;

/// Typing settles for this long before its host is asked again.
const SETTLE: Duration = Duration::from_millis(150);
const SHOWN: usize = 6;

pub(super) enum FolderTarget {
    Space {
        space: SpaceFilter,
        seen: String,
    },
    /// The detail belongs to the attached workbench itself, even in a standalone window.
    DueTask(String),
}

/// The field under 「换目录」 while a path there is typed.
pub(super) struct FolderField {
    target: FolderTarget,
    popup: Option<gpui::Point<gpui::Pixels>>,
    pub(super) field: Entity<Field>,
    _watch: [gpui::Subscription; 2],
    text: String,
    /// The folders in the typed path's folder, by full path, as its host listed them.
    listed: Option<Vec<String>>,
    error: Option<String>,
    /// Dropping the field or changing its text cancels the old reply, even across spaces.
    request: Option<gpui::Task<()>>,
    submit: bool,
}

impl FolderField {
    pub(super) fn left_detail(&self, open: Option<&String>) -> bool {
        matches!(&self.target, FolderTarget::DueTask(task) if Some(task) != open)
    }

    pub(super) fn sidebar_host(&self) -> Option<&str> {
        match &self.target {
            FolderTarget::Space { space, .. } => space.host.as_deref(),
            FolderTarget::DueTask(_) => None,
        }
    }

    fn matches(&self) -> Vec<&String> {
        matching(self.listed.as_deref().unwrap_or_default(), &self.text)
    }

    fn to_make(&self) -> Option<String> {
        to_make(self.listed.as_deref()?, &self.text)
    }
}

/// A path as typed splits into the folder to list and what to look for in it.
fn split(text: &str) -> (&str, &str) {
    match text.rfind('/') {
        Some(0) => ("/", &text[1..]),
        Some(at) => (&text[..at], &text[at + 1..]),
        None => (text, ""),
    }
}
fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
/// The listed folders whose name holds what follows the last `/`.
fn matching<'a>(listed: &'a [String], text: &str) -> Vec<&'a String> {
    let name = split(text).1;
    let want = name.to_lowercase();
    listed
        .iter()
        .find(|p| leaf(p) == name)
        .into_iter()
        .chain(
            listed
                .iter()
                .filter(|p| leaf(p) != name && leaf(p).to_lowercase().contains(&want)),
        )
        .take(SHOWN)
        .collect()
}
/// The folder to offer to make: what is typed, when it names one not listed there.
fn to_make(listed: &[String], text: &str) -> Option<String> {
    let name = split(text).1;
    let fresh = !name.is_empty() && !listed.iter().any(|p| leaf(p) == name);
    (fresh && (text.starts_with('/') || text.starts_with('~'))).then(|| text.to_owned())
}
/// A host built before `ListDirs` and `MakeDir` can't read the request at all.
fn refusal(error: &str) -> String {
    if error.starts_with("unsupported or invalid request") {
        t!("那台电脑上的 Fibo 太旧，还选不了那边的目录；更新它之后再试").into()
    } else {
        error.to_owned()
    }
}

impl Workbench {
    fn begin_space_folder_field(
        &mut self,
        target: SpaceFilter,
        popup: Option<gpui::Point<gpui::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self
            .sidebar_source(target.host.as_deref(), cx)
            .and_then(|w| w.workspace.spaces.iter().find(|s| s.id == target.id))
        else {
            return;
        };
        let seen = space.cwd.clone();
        self.begin_folder_field(
            FolderTarget::Space {
                space: target,
                seen,
            },
            popup,
            window,
            cx,
        );
    }

    /// 「输入那台电脑上的路径…」: the field, starting at home there.
    pub(super) fn begin_folder_field(
        &mut self,
        target: FolderTarget,
        popup: Option<gpui::Point<gpui::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = "~/".to_owned();
        let field = cx.new(|cx| {
            Field::new(t!("那台电脑上的路径"), &text, cx)
                .inline()
                .placeholder("~/code/project")
        });
        let events = cx.subscribe(&field, |this, _, event, cx| match event {
            FieldEvent::Submit => this.submit_folder_field(cx),
            FieldEvent::Cancel => {
                this.layout.folder_field = None;
                this.restore_shown_focus(cx);
                cx.notify();
            }
            FieldEvent::ClickOut => {}
        });
        // Fields notify for a blinking cursor too: only a changed text asks the host again.
        let changes = cx.observe(&field, |this, field, cx| {
            let text = field.read(cx).text.trim().to_owned();
            let Some(typing) = &mut this.layout.folder_field else {
                return;
            };
            if typing.text != text {
                typing.text = text;
                this.list_folders(true, cx);
                cx.notify();
            }
        });
        window.focus(&field.focus_handle(cx), cx);
        self.layout.folder_field = Some(FolderField {
            target,
            popup,
            field,
            _watch: [events, changes],
            text,
            listed: None,
            error: None,
            request: None,
            submit: false,
        });
        self.list_folders(false, cx);
        cx.notify();
    }
    fn folder_socket(&mut self, cx: &mut Context<Self>) -> Option<PathBuf> {
        let typing = self.layout.folder_field.as_ref()?;
        if let Some(owner) = self.sidebar_source(typing.sidebar_host(), cx) {
            return Some(owner.store.socket().to_owned());
        }
        self.layout.folder_field = None;
        self.error = Some(t!("那台电脑没连上").to_owned());
        cx.notify();
        None
    }

    fn list_folders(&mut self, settle: bool, cx: &mut Context<Self>) {
        let Some(socket) = self.folder_socket(cx) else {
            return;
        };
        let Some(typing) = &mut self.layout.folder_field else {
            return;
        };
        typing.listed = None;
        typing.error = None;
        typing.submit = false;
        let (path, query) = split(&typing.text);
        let request = Request::ListDirs {
            path: path.to_owned(),
            query: query.to_owned(),
        };
        typing.request = Some(cx.spawn(async move |this, cx| {
            if settle {
                cx.background_executor().timer(SETTLE).await;
            }
            let reply = cx
                .background_spawn(async move { crate::attach::ask(&socket, &request) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(typing) = &mut this.layout.folder_field else {
                    return;
                };
                match reply {
                    Ok(Reply::Dirs(dirs)) => {
                        typing.listed = Some(dirs);
                        if typing.submit {
                            this.submit_folder_field(cx);
                        }
                    }
                    Ok(r) => typing.error = Some(format!("unexpected reply: {r:?}")),
                    Err(e) => typing.error = Some(refusal(&e.to_string())),
                }
                cx.notify();
            });
        }));
    }
    /// Enter: the first folder offered.
    fn submit_folder_field(&mut self, cx: &mut Context<Self>) {
        let Some(typing) = &mut self.layout.folder_field else {
            return;
        };
        if typing.listed.is_none() {
            typing.submit = true;
            return;
        }
        match typing.matches().first() {
            Some(path) => {
                let path = (*path).clone();
                self.folder_chosen(&path, cx);
            }
            None => {
                typing.error = Some(t!("那里没有这个目录").into());
                cx.notify();
            }
        }
    }
    /// A todo's choice stays in its draft until the user ticks the box.
    pub(super) fn folder_chosen(&mut self, cwd: &str, cx: &mut Context<Self>) {
        let Some(typing) = self.layout.folder_field.take() else {
            return;
        };
        match typing.target {
            FolderTarget::Space { space, seen } => {
                self.layout.choosing_dir = None;
                self.on_sidebar_owner(space.host.as_deref(), cx, |w, cx| {
                    w.set_space_dir(&space.id, seen, cwd.to_owned(), cx);
                });
            }
            FolderTarget::DueTask(task) => self.set_due_folder(&task, cwd.to_owned()),
        }
        self.restore_shown_focus(cx);
        cx.notify();
    }
    /// Makes `path` there, then picks it for the same target.
    fn make_folder(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(socket) = self.folder_socket(cx) else {
            return;
        };
        let Some(typing) = &mut self.layout.folder_field else {
            return;
        };
        let made = cx.background_spawn(async move { rpc(&socket, &Request::MakeDir { path }) });
        typing.request = Some(cx.spawn(async move |this, cx| {
            let made = made.await;
            let _ = this.update(cx, |this, cx| match made {
                Ok(Reply::Text(path)) => this.folder_chosen(&path, cx),
                other => {
                    let why = match other {
                        Err(e) => refusal(&e.to_string()),
                        Ok(r) => format!("unexpected reply: {r:?}"),
                    };
                    if let Some(typing) = &mut this.layout.folder_field {
                        typing.error = Some(why);
                    }
                    cx.notify();
                }
            });
        }));
    }

    /// Under 「换目录」 on another computer: the button that starts typing a path there, or
    /// the field with the folders it finds and the one it would make.
    pub(super) fn remote_folder_rows(
        &self,
        space: &Space,
        cx: &Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let typing = self.layout.folder_field.as_ref().filter(|t| {
            t.popup.is_none()
                && matches!(&t.target, FolderTarget::Space { space: s, .. } if s.id == space.id)
        });
        let Some(typing) = typing else {
            let id = space.id.clone();
            return vec![
                button(
                    "empty-tab-dir-type",
                    t!("输入 {host} 上的路径…", host = self.host.name()),
                )
                .h(px(T::ROW * 0.8))
                .border_0()
                .px(px(T::S8))
                .text_size(px(T::SMALL))
                .text_color(T::color(T::link()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.begin_space_folder_field(SpaceFilter::local(id.clone()), None, window, cx)
                }))
                .into_any_element(),
            ];
        };
        self.folder_rows(typing, &self.host, cx)
    }

    /// A menu over a running tab uses the same picker as an empty tab. The
    /// field stays in the window, every path operation goes to its owner.
    pub(super) fn choose_space_folder(
        &mut self,
        target: SpaceFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if target.host.is_none() && !self.host.attached() {
            self.choose_space_dir(Some(target.id), window, cx);
            return;
        }
        let position = self
            .layout
            .space_menu
            .take()
            .map_or_else(|| gpui::point(px(T::S20), px(T::TOP)), |(_, at)| at);
        self.begin_space_folder_field(target, Some(position), window, cx);
    }

    pub(super) fn folder_popup(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let typing = self.layout.folder_field.as_ref()?;
        let at = typing.popup?;
        let owner = self.sidebar_source(typing.sidebar_host(), cx)?;
        Some(
            self.popup(at, self.folder_rows(typing, &owner.host, cx), cx, |this| {
                this.layout.folder_field = None
            }),
        )
    }

    fn folder_rows(
        &self,
        typing: &FolderField,
        host: &crate::attach::Host,
        cx: &Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let row = |id: String, words: String| {
            button(id, words)
                .h(px(T::ROW * 0.8))
                .border_0()
                .px(px(T::S8))
                .text_size(px(T::SMALL))
        };
        let mut rows = vec![
            div()
                .when(typing.popup.is_some(), |d| d.w_full())
                .when(typing.popup.is_none(), |d| d.w(px(T::HERE_WIDTH)))
                .h(px(T::ROW))
                .px(px(T::S8 - T::BORDER_WIDTH))
                .rounded(px(T::CONTROL_RADIUS))
                .border(px(T::BORDER_WIDTH))
                .border_color(T::color(T::focus()))
                .text_size(px(T::SMALL))
                .child(typing.field.clone())
                .into_any_element(),
        ];
        for (n, path) in typing.matches().into_iter().enumerate() {
            let chosen = path.clone();
            rows.push(
                row(
                    format!("empty-tab-dir-found-{n}"),
                    home_relative(host, path),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.folder_chosen(&chosen, cx)))
                .into_any_element(),
            );
        }
        if let Some(path) = typing.to_make() {
            rows.push(
                row(
                    "empty-tab-dir-make".into(),
                    t!("新建文件夹 {path}", path = path.clone()),
                )
                .text_color(T::color(T::link()))
                .on_click(cx.listener(move |this, _, _, cx| this.make_folder(path.clone(), cx)))
                .into_any_element(),
            );
        }
        if let Some(why) = &typing.error {
            rows.push(
                label(why.clone())
                    .text_size(px(T::SMALL))
                    .text_color(Tone::Danger.colors().1)
                    .into_any_element(),
            );
        }
        rows
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    /// Starts typing a path there for `space`, as its button does, and types `text`.
    pub fn visual_type_remote_folder(
        &mut self,
        space: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.layout.folder_field.is_none() {
            self.layout.choosing_dir = Some(space.to_owned());
            self.begin_space_folder_field(SpaceFilter::local(space.to_owned()), None, window, cx);
        }
        if let Some(typing) = &self.layout.folder_field {
            typing.field.update(cx, |f, cx| {
                f.set_text(text);
                cx.notify();
            });
        }
    }
    /// What the field offers: the folders found, the one it would make, and what it says.
    pub fn visual_remote_folder(&self) -> Option<(Vec<String>, Option<String>, Option<String>)> {
        let t = self.layout.folder_field.as_ref()?;
        let found = t.matches().into_iter().cloned().collect();
        Some((found, t.to_make(), t.error.clone()))
    }
    /// The folder space `id` has.
    pub fn visual_space_folder(&self, id: &str) -> Option<String> {
        (self.workspace.spaces.iter().find(|s| s.id == id)).map(|s| s.cwd.clone())
    }
    /// Enter, or a press on 「新建文件夹」.
    pub fn visual_choose_remote_folder(&mut self, make: bool, cx: &mut Context<Self>) {
        let made = self
            .layout
            .folder_field
            .as_ref()
            .and_then(FolderField::to_make);
        match made.filter(|_| make) {
            Some(path) => self.make_folder(path, cx),
            None => self.submit_folder_field(cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_complete_folder_name_wins_before_the_rows_are_cut() {
        let mut listed: Vec<_> = (0..SHOWN).map(|n| format!("/h/{n}-api-old")).collect();
        listed.push("/h/api".to_owned());
        let found = matching(&listed, "~/api");
        assert_eq!(found[0], "/h/api");
        assert_eq!(found.len(), SHOWN);
        assert_eq!(found[1], "/h/0-api-old");
    }

    #[test]
    fn what_is_typed_lists_its_folder_and_offers_to_make_a_new_one_there() {
        let listed = ["/h/code/site".to_owned(), "/h/code/Web".to_owned()];
        assert_eq!(split("~/code/we"), ("~/code", "we"));
        assert_eq!(split("~/code/"), ("~/code", ""));
        assert_eq!(split("/opt"), ("/", "opt"));
        assert_eq!(matching(&listed, "~/code/we"), [&listed[1]]);
        assert_eq!(matching(&listed, "~/code/").len(), 2);
        assert_eq!(
            to_make(&listed, "~/code/new"),
            Some("~/code/new".to_owned())
        );
        assert_eq!(to_make(&listed, "~/code/site"), None, "already there");
        assert_eq!(to_make(&listed, "~/code/"), None, "no name yet");
        assert_eq!(to_make(&listed, "code/new"), None, "not a path");
    }
    #[test]
    fn an_old_host_is_named_as_too_old() {
        assert!(
            refusal("unsupported or invalid request: unknown variant `ListDirs`").contains("太旧")
        );
        assert_eq!(refusal("那里没有"), "那里没有");
    }
}
