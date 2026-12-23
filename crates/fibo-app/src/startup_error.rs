//! The window shown when Fibo cannot open its workbench: why, and what to do next.
//! A wall of text left the user only one move, quitting; each way out is a button now.
use crate::{lifecycle, ui::theme::Theme as T, ui::widgets::button};
use fibo_core::backup::{self, Backup};
use gpui::{App, ClipboardItem, Context, FocusHandle, Window, WindowOptions, prelude::*, px};
use std::path::{Path, PathBuf};

/// Newer ones first; an older one is one `fibo backup restore` away.
const SHOWN: usize = 5;

pub struct StartupError {
    message: String,
    root: PathBuf,
    focus: FocusHandle,
    /// The first click on 重启后台 only asks: a host that cannot hand over ends every terminal.
    confirming: Option<lifecycle::RunningHost>,
    /// The dated copies `fibo backup restore` can put in the database's place, newest first.
    backups: Vec<Backup>,
    /// The first click on one only asks.
    restoring: Option<Backup>,
    /// It is being put there now.
    busy: bool,
    /// What the last button could not do.
    failed: Option<String>,
}

pub fn show(message: String, root: &Path, cx: &mut App) {
    log::error!("{message}");
    let root = root.to_path_buf();
    let mut backups = backup::list(&root).unwrap_or_else(|e| {
        log::warn!("list backups: {e}");
        vec![]
    });
    backups.truncate(SHOWN);
    let bounds = gpui::Bounds::centered(None, gpui::size(px(640.), px(420.)), cx);
    let options = WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
        ..Default::default()
    };
    if let Err(e) = cx.open_window(options, |window, cx| {
        cx.new(|cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            StartupError {
                message,
                root,
                focus,
                confirming: None,
                backups,
                restoring: None,
                busy: false,
                failed: None,
            }
        })
    }) {
        log::error!("error window: {e}");
    }
    cx.activate(true);
}

/// Opens this app again once this process is gone, then quits: the new process starts
/// from scratch, the host check included.
fn relaunch(cx: &mut App) -> std::io::Result<()> {
    fibo_platform::process::start_after_exit(
        std::process::id(),
        &std::env::current_exe()?,
        std::env::args_os().skip(1),
    )?;
    cx.quit();
    Ok(())
}

/// Runs this app's own `fibo`, which holds the host's locks while it swaps the files and
/// refuses while a host runs. The window itself never opens the database.
fn restore(root: &Path, backup: &Backup) -> std::io::Result<()> {
    let out = std::process::Command::new(lifecycle::host_program()?)
        .args(["backup", "restore", &backup.name(), "--runtime"])
        .arg(root)
        .output()?;
    if out.status.success() {
        log::info!("{}", String::from_utf8_lossy(&out.stdout).trim());
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    Err(std::io::Error::other(said.trim().to_owned()))
}

impl StartupError {
    /// The first click asks, the second swaps and opens again.
    fn pick(&mut self, backup: Backup, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.failed = None;
        if self.restoring.as_ref() != Some(&backup) {
            self.restoring = Some(backup);
            cx.notify();
            return;
        }
        self.busy = true;
        cx.notify();
        let root = self.root.clone();
        let swap = cx
            .background_executor()
            .spawn(async move { restore(&root, &backup) });
        cx.spawn(async move |this, cx| {
            let done = swap.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                this.restoring = None;
                this.failed = match done {
                    Err(e) => Some(t!("没能换成备份：{e}", e)),
                    Ok(()) => relaunch(cx).err().map(|e| t!("没能重新打开：{e}", e)),
                };
                cx.notify();
            })
        })
        .detach();
    }

    fn backup_section(&self, cx: &mut Context<Self>) -> gpui::Div {
        let buttons = self.backups.iter().enumerate().map(|(i, backup)| {
            let when = backup.when();
            let label = match &self.restoring {
                Some(b) if b == backup => t!("确认用 {when} 的备份打开", when),
                _ => t!("用 {when} 的备份打开", when),
            };
            let backup = backup.clone();
            button(("startup-backup", i), label)
                .on_click(cx.listener(move |this, _, _, cx| this.pick(backup.clone(), cx)))
        });
        let note = match (&self.restoring, self.busy) {
            (_, true) => Some(t!("正在换成备份…")),
            (Some(_), _) => Some(t!(
                "这份备份之后改的空间、待办、标签和名字不会在里面，对话记录会从日志重新读。现在的库改名留在原处，不删。手机上刚发过的操作，先看屏幕再决定要不要重发。"
            )),
            _ => None,
        };
        gpui::div()
            .flex()
            .flex_col()
            .gap(px(T::S8))
            .child(t!("用备份打开"))
            .child(
                gpui::div()
                    .flex()
                    .flex_wrap()
                    .gap(px(T::S8))
                    .children(buttons),
            )
            .children(note.map(|n| gpui::div().child(n)))
    }
}

impl Render for StartupError {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let log = self.root.join("host.log");
        let target = self.confirming.clone().or_else(lifecycle::restart_target);
        let restart_label = match &self.confirming {
            Some(host) if host.build.handoff => t!("确认重启后台并接管终端"),
            Some(_) => t!("确认重启后台：正在运行的终端会结束"),
            None => t!("重启后台"),
        };
        let mut actions = gpui::div().flex().flex_wrap().gap(px(T::S8)).child(
            button("startup-retry", t!("重试")).on_click(cx.listener(|this, _, _, cx| {
                if let Err(e) = relaunch(cx) {
                    this.failed = Some(t!("没能重新打开：{e}", e));
                    cx.notify();
                }
            })),
        );
        // A host that still runs has the database open: only its restart is offered then.
        let backups =
            (target.is_none() && !self.backups.is_empty()).then(|| self.backup_section(cx));
        if let Some(host) = target {
            actions = actions.child(button("startup-restart-host", restart_label).on_click(
                cx.listener(move |this, _, _, cx| {
                    if this.confirming.is_none() {
                        this.confirming = Some(host.clone());
                        cx.notify();
                        return;
                    }
                    match lifecycle::restart_host(&this.root, &host) {
                        Ok(()) => cx.quit(),
                        Err(e) => {
                            this.confirming = None;
                            this.failed = Some(t!("没能重启后台：{e}", e));
                            cx.notify();
                        }
                    }
                }),
            ));
        }
        let shown_log = log.clone();
        actions = actions
            .child(
                button(
                    "startup-log",
                    crate::ui::words::local(t!("在访达中显示日志")),
                )
                .on_click(move |_, _, cx| cx.reveal_path(&shown_log)),
            )
            .child(button("startup-copy", t!("复制错误")).on_click(cx.listener(
                |this, _, _, cx| {
                    let log = this.root.join("host.log");
                    cx.write_to_clipboard(ClipboardItem::new_string(format!(
                        "{}\n\n{}",
                        this.message,
                        log.display()
                    )));
                },
            )))
            .child(button("startup-quit", t!("退出")).on_click(|_, _, cx| cx.quit()));
        gpui::div()
            .id("startup-error")
            .size_full()
            .p(px(T::S16))
            .flex()
            .flex_col()
            .gap(px(T::S12))
            .overflow_y_scroll()
            .bg(T::surface(T::app()))
            .text_color(T::color(T::primary()))
            .text_size(px(T::BODY_SIZE))
            .track_focus(&self.focus)
            .child(gpui::div().child(t!("Fibo 没能打开工作台")))
            .child(gpui::div().child(self.message.clone()))
            .child(
                gpui::div()
                    .text_size(px(T::META))
                    .text_color(T::color(T::secondary()))
                    .child(t!("后台日志：{path}", path = log.display())),
            )
            .children(self.failed.clone().map(|f| {
                gpui::div()
                    .text_color(crate::ui::tone::Tone::Danger.ink())
                    .child(f)
            }))
            .child(actions)
            .children(backups)
    }
}
