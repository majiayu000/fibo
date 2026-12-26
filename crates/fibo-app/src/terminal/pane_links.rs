//! Links and path words under the pointer, and opening them.
use super::{Hovered, Pane, PaneEvent};
use crate::terminal::screen;
use fibo_core::protocol::{Reply, Request};
use gpui::{Context, prelude::*};
use std::path::Path;

impl Pane {
    /// Checks a hovered path word on disk off the UI thread. A relative one also asks the
    /// host where the program is now, then checks again, so a `cd` since the last hover is
    /// followed. Remote panes skip both disk checks and CWD RPCs because remote paths cannot
    /// be opened locally.
    pub(super) fn hover_word(&mut self, word: Option<screen::Link>, cx: &mut Context<Self>) {
        if word == self.links.hover_word {
            return;
        }
        self.links.hover_word = word.clone();
        if word.is_none() || self.elsewhere() {
            self.links.hover_check = None;
            self.hover_cwd_task = None;
            if self.links.hover_path.take().is_some() {
                self.links.hover_hints = None;
                if self.links.modifiers.secondary() {
                    cx.notify();
                }
            }
            return;
        }
        let Some(word) = word else { return };
        self.check_hover_path(word.clone(), cx);
        // Asked for absolute paths too: the menu copies a path relative to it.
        // Stored as a cancellable, briefly debounced task so sweeping across logs
        // does not fire dozens of concurrent TerminalCwd RPCs.
        let socket = self.socket.clone();
        let id = self.terminal.clone();
        self.hover_cwd_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(60))
                .await;
            let reply = cx
                .background_spawn(async move {
                    crate::attach::ask(&socket, &Request::TerminalCwd { id })
                })
                .await;
            if let Ok(Reply::Cwd(cwd)) = reply {
                this.update(cx, |pane, cx| {
                    pane.cwd_asked = Some(std::time::Instant::now());
                    pane.cwd = Some(cwd.into());
                    if pane.links.hover_word.as_ref() == Some(&word) {
                        pane.check_hover_path(word.clone(), cx);
                    }
                })
                .ok();
            }
        }));
    }
    /// The machine this terminal runs on.
    pub fn host(&self) -> crate::attach::Host {
        crate::attach::Host::of(&self.socket)
    }
    /// Its files are on another machine: a terminal of a host reached through its forward.
    fn elsewhere(&self) -> bool {
        self.host().attached()
    }
    /// The whole word when it names a file, else a piece of a broken one that does.
    /// Runs filesystem existence and editor-plan checks on a background thread so slow
    /// mounts never stall GPUI hover or render frames.
    fn check_hover_path(&mut self, word: screen::Link, cx: &mut Context<Self>) {
        if self.elsewhere() {
            self.links.hover_check = None;
            if self.links.hover_path.take().is_some() {
                self.links.hover_hints = None;
                cx.notify();
            }
            return;
        }
        let cwd = self.cwd.clone();
        let editor = crate::ui::terminal_text::current().editor;
        let check_word = word.clone();
        self.links.hover_check = Some(cx.spawn(async move |this, cx| {
            let resolved = cx
                .background_spawn(async move {
                    let cwd_ref = cwd.as_deref();
                    [
                        (Some(check_word.uri.as_str()), true),
                        (check_word.alone.as_deref(), false),
                    ]
                    .into_iter()
                    .find_map(|(candidate, whole)| {
                        let candidate = candidate?;
                        let path =
                            screen::resolve_path(candidate, cwd_ref).filter(|p| p.exists())?;
                        let hovered = Hovered {
                            path,
                            at: screen::split_position(candidate).1,
                            whole,
                            cwd: cwd_ref.map(Path::to_owned),
                        };
                        let normal = crate::ui::words::local(&super::super::open_path::hint(
                            &super::super::open_path::plan(
                                &hovered.path,
                                hovered.at,
                                editor,
                                false,
                                super::super::open_path::installed,
                            ),
                        ));
                        let reveal = crate::ui::words::local(&super::super::open_path::hint(
                            &super::super::open_path::plan(
                                &hovered.path,
                                hovered.at,
                                editor,
                                true,
                                super::super::open_path::installed,
                            ),
                        ));
                        Some((hovered, (normal, reveal)))
                    })
                })
                .await;
            this.update(cx, |pane, cx| {
                if pane.links.hover_word.as_ref() != Some(&word) {
                    return;
                }
                let (found, hints) = match resolved {
                    Some((hovered, hints)) => (Some(hovered), Some(hints)),
                    None => (None, None),
                };
                if found != pane.links.hover_path || hints != pane.links.hover_hints {
                    pane.links.hover_path = found;
                    pane.links.hover_hints = hints;
                    if pane.links.modifiers.secondary() {
                        cx.notify();
                    }
                }
            })
            .ok();
        }));
    }
    /// The hovered path that exists, while its word is still on screen where it was.
    pub(super) fn shown_target(&self) -> Option<&Hovered> {
        let word = self.links.hover_word.as_ref()?;
        (self.screen.path_at(word.row, word.col) == Some(word))
            .then_some(self.links.hover_path.as_ref())
            .flatten()
    }
    /// The path under the pointer, for a click or the pane menu.
    pub fn path_target(&self) -> Option<Hovered> {
        self.shown_target().cloned()
    }
    /// While ⌘ is held over a link or path: what a click does, and how to only show it.
    pub(super) fn click_hint(&self) -> Option<String> {
        if !self.links.modifiers.secondary() {
            return None;
        }
        if let Some((row, col)) = self.links.hover_link
            && let Some(link) = self.screen.link_at(row, col)
        {
            let hint = match screen::file_uri(&link.uri) {
                Some(_) if self.links.modifiers.alt => {
                    super::super::open_path::hint(&super::super::open_path::Plan::Reveal {
                        executable: false,
                    })
                }
                Some(_) => super::super::open_path::hint(&super::super::open_path::Plan::OpenFile),
                None if screen::remote_service(&link.uri, self.elsewhere()) => {
                    t!("服务在 {host} 上，点击复制链接", host = self.host().name())
                }
                None => t!("⌘ 点击在浏览器打开").into(),
            };
            return Some(format!("{} · {}", crate::ui::words::local(&hint), link.uri));
        }
        let _target = self.shown_target()?;
        let (normal, reveal) = self.links.hover_hints.as_ref()?;
        Some(if self.links.modifiers.alt {
            reveal.clone()
        } else {
            normal.clone()
        })
    }
    pub(super) fn set_modifiers(&mut self, modifiers: gpui::Modifiers, cx: &mut Context<Self>) {
        let shows = |m: &gpui::Modifiers| (m.secondary(), m.secondary() && m.alt);
        if shows(&modifiers) != shows(&self.links.modifiers) {
            cx.notify();
        }
        self.links.modifiers = modifiers;
    }
    fn open_plan(target: &Hovered, reveal: bool) -> super::super::open_path::Plan {
        super::super::open_path::plan(
            &target.path,
            target.at,
            crate::ui::terminal_text::current().editor,
            reveal,
            super::super::open_path::installed,
        )
    }
    /// What clicking `target` would do, in the words of the menu entry.
    pub fn open_title(target: &Hovered) -> String {
        use super::super::open_path::Plan;
        match Self::open_plan(target, false) {
            Plan::Reveal { .. } => crate::ui::words::local(t!("在访达中显示（可执行文件不运行）")),
            Plan::OpenFolder => crate::ui::words::local(t!("在访达中打开")),
            Plan::OpenFile => t!("打开").into(),
            Plan::Editor { name, line, .. } => t!("在 {name} 打开第 {line} 行", name, line),
            Plan::Terminal { line, .. } => t!("用 $EDITOR 打开第 {line} 行", line),
        }
    }
    /// Opens `target` by the rules in `open_path`; `reveal` only shows it in Finder.
    pub fn open_target(&mut self, target: &Hovered, reveal: bool, cx: &mut Context<Self>) {
        use super::super::open_path::Plan;
        // Every way to open a path comes here: an attached host's file is on its machine,
        // and one here by the same path is another file.
        if self.elsewhere() {
            let host = self.host().name();
            self.show_toast(t!("这个文件在 {host} 上，这里打不开", host), cx);
            return;
        }
        match Self::open_plan(target, reveal) {
            Plan::Reveal { executable } => {
                cx.reveal_path(&target.path);
                if executable {
                    self.show_toast(
                        crate::ui::words::local(t!("可执行文件只在访达中显示，不会运行")),
                        cx,
                    );
                }
            }
            Plan::OpenFolder | Plan::OpenFile => cx.open_with_system(&target.path),
            Plan::Editor {
                name,
                program,
                args,
                ..
            } => {
                let task = cx.background_spawn(async move {
                    let mut command = std::process::Command::new(program);
                    fibo_platform::process::no_console(&mut command);
                    let mut child = command
                        .args(args)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn()?;
                    // The tool hands the file to the editor and exits; reap it.
                    child.wait().map(|_| ())
                });
                cx.spawn(async move |this, cx| {
                    if let Err(e) = task.await {
                        this.update(cx, |pane, cx| {
                            pane.show_toast(t!("没能用 {name} 打开：{e}", name, e), cx)
                        })
                        .ok();
                    }
                })
                .detach();
            }
            Plan::Terminal { command, .. } => {
                let cwd = target
                    .path
                    .parent()
                    .unwrap_or(Path::new("/"))
                    .to_string_lossy()
                    .into_owned();
                cx.emit(PaneEvent::Run { command, cwd });
            }
        }
    }
    /// Copies `text` and says so in the corner.
    pub fn copy_note(
        &mut self,
        text: String,
        note: impl Into<gpui::SharedString>,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.show_toast(note, cx);
    }
}
