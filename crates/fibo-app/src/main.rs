// A window, not a console program: Windows opens no command prompt beside it. Other systems
// ignore the attribute.
#![windows_subsystem = "windows"]
// `t!` and `not_ui!` (fibo_core::i18n) in every module.
#[macro_use]
extern crate fibo_core;

mod agent_hooks;
mod app_log;
mod app_menu;
mod attach;
mod connection;
mod desktop;
#[cfg(feature = "visual-test")]
mod harness;
mod host;
mod keymap;
mod lifecycle;
mod machines;
mod model;
mod startup_error;
mod sync;
mod terminal;
mod ui;
mod update;
mod workbench;

use ui::theme;

use fibo_core::{model::*, protocol::*};
use gpui::{
    App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, point, px, size,
};
use std::{
    io,
    path::{Path, PathBuf},
};

fn ensure_host(root: &Path) -> io::Result<()> {
    if lifecycle::connected_host(&root.join("workbench.sock"))? {
        let Some(stale) = lifecycle::stale_target() else {
            return Ok(());
        };
        // A host that can hand its terminals over is updated at once, terminals and all.
        if stale.build.handoff {
            lifecycle::spawn_host(root, Some(&stale))?;
            lifecycle::forget_stale_host();
            return Ok(());
        }
        // An older host with no terminal running is swapped for this app's own at once;
        // one with terminals waits for the user, since a restart ends them.
        let idle = matches!(
            rpc(&root.join("workbench.sock"), &Request::Workspace),
            Ok(Reply::Workspace(w)) if !w.terminals.iter().any(|t| t.state == ProcessState::Running)
        );
        if !idle {
            return Ok(());
        }
        lifecycle::stop_host(root, &stale)?;
        lifecycle::forget_stale_host();
    }
    lifecycle::spawn_host(root, None)
}

pub(crate) use app_menu::{ChooseAppearance, ShowMenuPanel, ShowSettings, set_menus};

/// The top bar is the title bar: the traffic lights sit inside it, over the window's own gray.
fn window_options(bounds: Bounds<gpui::Pixels>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(theme::Theme::SIDEBAR + 444.), px(480.))),
        titlebar: Some(TitlebarOptions {
            title: Some("Fibo".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(
                px(theme::Theme::TRAFFIC_LIGHT_X),
                px(theme::Theme::TRAFFIC_LIGHT_Y),
            )),
        }),
        window_background: ui::backdrop::window_background(),
        ..Default::default()
    }
}
fn load_workspace(root: &Path) -> io::Result<Workspace> {
    let host = attach::Host::of(root);
    if host.attached() {
        return load_attached_workspace(&host, &attach::Attempt::default());
    }
    ensure_host(root)?;
    let socket = root.join("workbench.sock");
    read_workspace(
        |request| rpc(&socket, request),
        || {
            // The desktop starts the app in a system directory. Use home there and the
            // launch directory when the user started it from a shell.
            let cwd = std::env::current_dir()?;
            let dir = match fibo_platform::dirs::home() {
                Some(home) if fibo_platform::dirs::is_system_start(&cwd) => home,
                _ => cwd,
            };
            Ok(dir.to_string_lossy().into_owned())
        },
    )
}

/// Use the same connected forward for the workspace and its default space. A settings
/// change can close that connection, but cannot reroute those requests to its replacement.
fn load_attached_workspace(
    host: &attach::Host,
    attempt: &attach::Attempt,
) -> io::Result<Workspace> {
    let mut stream = host.workspace_connection(attempt)?;
    read_workspace(
        |request| {
            attempt.check()?;
            // The opening read went with Hello. A default-space edit still
            // waits for the actual workspace on this same connection.
            if !matches!(request, Request::Workspace) {
                send(&mut stream, CONTROL, request)?;
            }
            match receive_reply(&mut stream)? {
                Reply::Error(message) => Err(io::Error::other(message)),
                reply => Ok(reply),
            }
        },
        || {
            host.home()
                .ok_or_else(|| io::Error::other("attached home missing"))
        },
    )
}

fn read_workspace(
    mut ask: impl FnMut(&Request) -> io::Result<Reply>,
    default_space_dir: impl FnOnce() -> io::Result<String>,
) -> io::Result<Workspace> {
    let mut workspace = match ask(&Request::Workspace)? {
        Reply::Workspace(w) => w,
        _ => return Err(io::Error::other("workspace response missing")),
    };
    if workspace.spaces.is_empty() {
        let cwd = default_space_dir()?;
        if let Reply::Workspace(w) = ask(&Request::Edit {
            request: None,
            edit: Edit::AddSpace(Space {
                id: "default".into(),
                name: t!("工作空间").into(),
                cwd,
            }),
        })? {
            workspace = w;
        }
    }
    Ok(workspace)
}
/// Standalone attachments must never fall back to opening a local host in their runtime.
fn load_startup_workspace(
    root: &Path,
    attached_host: Option<&str>,
    start: impl FnOnce(&str, &Path, &attach::Attempt) -> io::Result<attach::Host>,
) -> io::Result<Workspace> {
    let Some(host) = attached_host else {
        return load_workspace(root);
    };
    let attempt = attach::Attempt::default();
    let attached = start(host, root, &attempt)?;
    load_attached_workspace(&attached, &attempt)
}

fn reopen_window(root: &Path, attached_host: Option<&str>, cx: &mut App) {
    if let Some(handle) = cx.windows().first().copied() {
        let _ = handle.update(cx, |_, window, _| window.activate_window());
        cx.activate(true);
        return;
    }
    match load_startup_workspace(root, attached_host, attach::start) {
        Ok(workspace) => {
            let bounds = Bounds::centered(
                None,
                size(
                    px(theme::Theme::WINDOW_WIDTH),
                    px(theme::Theme::WINDOW_HEIGHT),
                ),
                cx,
            );
            if let Err(e) = cx.open_window(window_options(bounds), |window, cx| {
                cx.new(|cx| {
                    workbench::Workbench::new(root.join("workbench.sock"), workspace, window, cx)
                })
            }) {
                log::warn!("reopen: {e}");
            }
            cx.activate(true);
        }
        Err(e) => show_startup_error(e.to_string(), root, cx),
    }
}
fn show_startup_error(message: String, root: &Path, cx: &mut App) {
    startup_error::show(message, root, cx);
}
// Finder launches do not inherit run.sh. Enable the same event-driven idle policy
// before GPUI or any application thread is created. The retained back buffer redraws
// only what changed between frames, so a spinner repaints a few cells, not the window.
fn main() {
    // SAFETY: this is the first operation in main, before spawning threads.
    unsafe {
        std::env::set_var("GPUI_PAUSE_IDLE_DISPLAY_LINK", "1");
        std::env::set_var("GPUI_RETAINED_BACKBUFFER", "1");
    }
    #[cfg(feature = "visual-test")]
    harness::mark_main();
    // Before the logger reads MOORING_LOG: FIBO_LOG is its other name (run() does it again).
    fibo_core::legacy::adopt_old_env();
    // First, so `record_panics` wraps the log's panic hook and both get every panic.
    app_log::start();
    record_panics();
    ui::language::apply();
    if let Err(error) = run() {
        log::error!("{error}");
        std::process::exit(1);
    }
}
/// The isolated runtime of a visual-evidence run, so every way out can stop its host.
#[cfg(feature = "visual-test")]
static EVIDENCE_RUNTIME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
/// A visual-evidence run owns the host it started: the host outlives the app by design
/// (terminals survive a restart), so left alone it keeps the run's shells, and any load
/// a script typed into them, running with nobody attached. Ending the host closes its
/// PTYs and the shells with them.
#[cfg(feature = "visual-test")]
fn stop_evidence_host() {
    let Some(root) = EVIDENCE_RUNTIME.get() else {
        return;
    };
    let escaped: String = root
        .display()
        .to_string()
        .chars()
        .flat_map(|c| {
            let special = ".^$*+?()[]{}|\\".contains(c);
            special
                .then_some('\\')
                .into_iter()
                .chain(std::iter::once(c))
        })
        .collect();
    let _ = std::process::Command::new("/usr/bin/pkill")
        .args([
            "-TERM",
            "-f",
            &format!("(mooring|fibo) serve --runtime {escaped}( |$)"),
        ])
        .status();
}
/// macOS crash reports keep only the stack, so every panic's message and place is also
/// appended to crash.log in the log folder (`~/Library/Logs/Fibo` on a Mac). A failed visual-evidence check exits
/// with 101 instead of aborting, so a scripted run raises no "quit unexpectedly" dialog.
fn record_panics() {
    let log = fibo_platform::dirs::logs().map(|dir| dir.join("crash.log"));
    let scripted = std::env::args().any(|arg| arg == "--visual-evidence");
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        if let Some(log) = &log {
            use std::io::Write;
            let thread = std::thread::current();
            let entry = format!(
                "[{}] {} pid {} thread {}{}\n{info}\n{}\n\n",
                local_time(),
                std::env::args().collect::<Vec<_>>().join(" "),
                std::process::id(),
                thread.name().unwrap_or("unnamed"),
                if scripted { " (visual evidence)" } else { "" },
                std::backtrace::Backtrace::force_capture(),
            );
            let _ = std::fs::create_dir_all(log.parent().unwrap_or(Path::new("/")));
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)
            {
                let _ = file.write_all(entry.as_bytes());
            }
        }
        if scripted {
            #[cfg(feature = "visual-test")]
            stop_evidence_host();
            let _ = io::Write::flush(&mut io::stderr());
            fibo_platform::process::exit_now(101);
        }
    }));
}
fn local_time() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let t = fibo_platform::clock::local(now);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    )
}
fn run() -> io::Result<()> {
    // Declared CLIs first: menus, settings and commands all read the registry.
    // An install from before the rename to Mooring: its variables and config first.
    fibo_core::legacy::adopt_old_env();
    fibo_core::legacy::move_old_config();
    fibo_core::agent::install();
    fibo_core::action::install();
    fibo_core::rule::install();
    fibo_core::sidebar::install();
    fibo_core::hook::install();
    fibo_core::decoration::install();
    fibo_core::effect::install();
    fibo_core::quota::install();
    let args: Vec<String> = std::env::args().collect();
    // Without the feature the flag would be ignored and the app would just run, so a
    // scripted run waits out its timeout with no picture. Say so and stop instead: the
    // shared target/debug binary is often a plain build made by another checkout.
    #[cfg(not(feature = "visual-test"))]
    if args.iter().any(|a| a == "--visual-evidence") {
        return Err(io::Error::other(t!(
            "这个版本没编进截图场景（visual-test），--visual-evidence 不起作用；用 cargo build -p fibo-app --features fibo-app/visual-test 重编"
        )));
    }
    // `--attach <host>`: another machine's host, through an ssh forward this window keeps.
    let attach = match args.iter().position(|a| a == "--attach") {
        Some(i) => Some(
            (args.get(i + 1).filter(|h| !h.starts_with("--")))
                .ok_or_else(|| io::Error::other("--attach needs a host from machines.json"))?
                .clone(),
        ),
        None => None,
    };
    let root = if let Some(i) = args.iter().position(|a| a == "--runtime") {
        PathBuf::from(
            args.get(i + 1)
                .ok_or_else(|| io::Error::other("--runtime needs a directory"))?,
        )
    } else if let Some(host) = &attach {
        attach::root(host)?
    } else {
        fibo_core::legacy::runtime_dir(
            &fibo_platform::dirs::home().ok_or_else(|| io::Error::other("HOME unavailable"))?,
        )
    };
    fibo_core::plugin_context::set_runtime(&root);
    // An attached window is one beside this machine's own, with its own lock: opening it
    // again brings the same window back, before a second forward starts.
    let instance_dir = match attach {
        Some(_) => root.join("client"),
        None => fibo_core::legacy::share_dir(
            &fibo_platform::dirs::home().ok_or_else(|| io::Error::other("HOME unavailable"))?,
        )
        .join("mooring-client"),
    };
    // Visual evidence uses its explicitly isolated runtime without forwarding to or
    // replacing the user's running workbench.
    #[cfg(feature = "visual-test")]
    let instance_dir = if args.iter().any(|arg| arg == "--visual-evidence") {
        root.join("visual-client")
    } else {
        instance_dir
    };
    let (_instance, mut reopen) = match lifecycle::Instance::acquire(&instance_dir)? {
        lifecycle::Admission::Forwarded => return Ok(()),
        lifecycle::Admission::Primary(guard, events) => (guard, events),
    };
    let initial = load_startup_workspace(&root, attach.as_deref(), attach::start);
    let icon_file = instance_dir.join("app-icon");
    #[cfg(feature = "visual-test")]
    let evidence = args
        .iter()
        .position(|a| a == "--visual-evidence")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    #[cfg(feature = "visual-test")]
    if evidence.is_some() {
        let _ = EVIDENCE_RUNTIME.set(root.clone());
    }
    let app = gpui_platform::application().with_assets(ui::icons::Assets);
    let reopen_root = root.clone();
    let reopen_host = attach.clone();
    app.on_reopen(move |cx| reopen_window(&reopen_root, reopen_host.as_deref(), cx));
    app.run(move |cx: &mut App| {
        use futures::StreamExt;
        app_menu::install(cx);
        cx.on_app_quit(|_| async { attach::stop() }).detach();
        #[cfg(feature = "visual-test")]
        cx.on_app_quit(|_| async { stop_evidence_host() }).detach();
        cx.on_action(|_: &ShowMenuPanel, _| desktop::show());
        cx.on_action(|choice: &ChooseAppearance, cx| {
            use ui::appearance::{self, Mode};
            let done = if let Some(&mode) = Mode::ALL.get(choice.0) {
                appearance::set_mode(mode, cx)
            } else {
                let entry = cx
                    .try_global::<ui::themes::Themes>()
                    .and_then(|t| t.entries.get(choice.0 - Mode::ALL.len()))
                    .map(|e| (e.id.clone(), e.light()));
                let Some((id, light)) = entry else { return };
                appearance::set_theme(&id, light, true, cx)
            };
            if let Err(error) = done {
                cx.set_global(desktop::Status(error));
            }
            set_menus(cx);
        });
        cx.on_action(|_: &ShowSettings, cx| {
            for handle in cx.windows() {
                if let Some(handle) = handle.downcast::<workbench::Workbench>() {
                    let _ = handle.update(cx, |view, window, cx| {
                        window.activate_window();
                        view.show_settings(window, cx);
                    });
                    break;
                }
            }
        });
        cx.set_global(ui::appearance::Appearance::load());
        ui::themes::start(cx);
        ui::color_migration::run(cx);
        cx.set_global(ui::space_themes::SpaceThemes::load());
        cx.set_global(ui::style::Style::load());
        cx.set_global(ui::peek::PeekChoice::load());
        cx.set_global(ui::pr_checks::PrChecks::load());
        cx.set_global(ui::hook_hint::HookHint::load());
        cx.set_global(ui::pinned_ask::PinnedAsk::load());
        cx.set_global(ui::running_spin::RunningSpin::load());
        cx.set_global(keymap::Keymap::load());
        if attach.is_none() && initial.is_ok() {
            ui::appearance::share_launch_colors(&root, cx);
        }
        ui::appearance::apply(cx);
        update::start(cx);
        set_menus(cx);
        let wake_root = root.clone();
        let wake_host = attach.clone();
        cx.spawn(async move |cx| {
            while reopen.next().await.is_some() {
                cx.update(|cx| reopen_window(&wake_root, wake_host.as_deref(), cx));
            }
        })
        .detach();
        let icon = ui::app_icon::AppIcon::load(&icon_file);
        desktop::set_dock_icon(icon.dock_png());
        cx.set_global(ui::app_icon::Chosen {
            icon,
            file: icon_file.clone(),
        });
        if let Err(error) = register_symbols() {
            log::warn!("bundled symbol font: {error}");
            cx.quit();
            return;
        }
        // Ghostty's default face ships inside Ghostty; without a bundled copy, machines
        // lacking an installed JetBrains Mono fall back to Menlo and look different.
        if let Err(error) = cx
            .text_system()
            .add_fonts(ui::theme::BUNDLED_MONO.map(Into::into).to_vec())
        {
            log::warn!("bundled terminal font: {error}");
        }
        let workspace = match initial {
            Ok(w) => w,
            Err(e) => {
                show_startup_error(e.to_string(), &root, cx);
                return;
            }
        };
        let socket = root.join("workbench.sock");
        let mut desktop_events = desktop::start(&socket, workspace.clone(), cx);
        if fibo_core::update::SUPPORTED && fibo_core::update::KEEPS_TERMINALS && attach.is_none() {
            match fibo_core::update::RunningTerminals::check_record(&root, &workspace) {
                Ok(Some(n)) => log::info!("verified {n} terminals after update"),
                Ok(None) => {}
                Err(e) => {
                    log::warn!("update handoff: {e}");
                    cx.set_global(desktop::Status(t!("无法核对更新前后的终端（{e}）", e)));
                }
            }
        }
        let desktop_root = root.clone();
        cx.spawn(async move |cx| {
            while let Some(event) = desktop_events.next().await {
                let route = match event {
                    desktop::NativeEvent::Route(route) => route,
                    desktop::NativeEvent::AllowNotification(token) => {
                        let (socket, instance, token) =
                            if let Some((id, value)) = desktop::routed(&token) {
                                let socket = cx.update(|cx| {
                                    cx.windows().iter().find_map(|handle| {
                                        handle
                                            .downcast::<workbench::Workbench>()?
                                            .read(cx)
                                            .ok()?
                                            .notice_socket(id, cx)
                                    })
                                });
                                let Some(socket) = socket else {
                                    cx.update(|cx| {
                                        cx.set_global(desktop::Status(
                                            t!("通知来自已断开的电脑，请重新连接后查看").to_owned(),
                                        ))
                                    });
                                    continue;
                                };
                                (socket, Some(id.to_owned()), value.to_owned())
                            } else {
                                (desktop_root.join("workbench.sock"), None, token)
                            };
                        let request = Request::AllowNotification { token };
                        let result = cx
                            .background_spawn(async move {
                                match instance {
                                    Some(id) => {
                                        fibo_core::delivery::attempt_on(&socket, &id, &request)
                                            .into_result()
                                    }
                                    None => rpc(&socket, &request),
                                }
                            })
                            .await;
                        if let Err(error) = result {
                            cx.update(|cx| cx.set_global(desktop::Status(error.to_string())));
                        }
                        continue;
                    }
                };
                cx.update(|cx| {
                    if let Some(message) = route
                        .strip_prefix("error:")
                        .or_else(|| route.strip_prefix("notice:"))
                    {
                        cx.set_global(desktop::Status(message.into()));
                        return;
                    }
                    reopen_window(&desktop_root, attach.as_deref(), cx);
                    if !route.is_empty() {
                        for handle in cx.windows() {
                            if let Some(handle) = handle.downcast::<workbench::Workbench>() {
                                let _ = handle.update(cx, |view, window, cx| {
                                    // The panel's 查看诊断 while the host cannot be reached.
                                    if route == desktop::DIAGNOSTICS {
                                        view.show_diagnostics(window, cx)
                                    } else if let Some(id) =
                                        route.strip_prefix(desktop::FIRST_PROMPT)
                                    {
                                        view.open_first_prompt(id, window, cx)
                                    } else {
                                        view.open_notice(&route, window, cx)
                                    }
                                });
                                break;
                            }
                        }
                    }
                });
            }
        })
        .detach();
        let bounds = Bounds::centered(
            None,
            size(
                px(theme::Theme::WINDOW_WIDTH),
                px(theme::Theme::WINDOW_HEIGHT),
            ),
            cx,
        );
        let result = cx.open_window(window_options(bounds), |window, cx| {
            cx.new(|cx| workbench::Workbench::new(socket, workspace, window, cx))
        });
        #[cfg(feature = "visual-test")]
        harness::start(result.as_ref().ok().copied(), evidence.clone(), cx);
        if let Err(e) = result {
            log::error!("open workbench: {e}");
            cx.quit();
        }
        cx.activate(true);
    });
    Ok(())
}

/// Register only in this process. GPUI's memory font loader skips symbol-only
/// faces without an ASCII `m`; CoreText must see this face for its cascade.
fn register_symbols() -> Result<(), &'static str> {
    fibo_platform::desktop::register_font(include_bytes!(
        "../assets/SymbolsNerdFontMono-Regular.ttf"
    ))
}

/// Translated UI strings consumed directly by `native.m` (outside `desktop.rs` panel JSON).
fn native_word_cstr(key: &str) -> Option<&'static std::ffi::CStr> {
    static WORDS: std::sync::OnceLock<std::collections::HashMap<&'static str, std::ffi::CString>> =
        std::sync::OnceLock::new();
    let words = WORDS.get_or_init(|| {
        [
            ("copied_error", t!("已复制错误")),
            ("spoken_sep", t!("，")),
            ("notify_needs_app", t!("系统通知需要从 Fibo.app 启动")),
            ("notify_allowed", t!("系统通知已允许")),
            (
                "notify_denied",
                t!("系统未允许通知，请在系统设置中手动打开 Fibo 通知；工作台列表仍可使用"),
            ),
        ]
        .into_iter()
        .filter_map(|(k, v)| Some((k, std::ffi::CString::new(v.replace('\0', " ")).ok()?)))
        .collect()
    });
    words.get(key).map(std::ffi::CString::as_c_str)
}

/// C entry point read by `native.m` so `main.rs` needs no platform `#[cfg]` boundary bypass.
///
/// # Safety
/// `key`, when non-null, must point to a valid NUL-terminated C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fibo_native_word(key: *const std::ffi::c_char) -> *const std::ffi::c_char {
    if key.is_null() {
        return std::ptr::null();
    }
    let Ok(key) = unsafe { std::ffi::CStr::from_ptr(key) }.to_str() else {
        return std::ptr::null();
    };
    native_word_cstr(key).map_or(std::ptr::null(), std::ffi::CStr::as_ptr)
}

#[cfg(test)]
mod startup_tests {
    use super::*;

    #[test]
    fn window_minimum_leaves_room_for_the_terminal_beside_the_sidebar() {
        let options = window_options(Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(1440.), px(900.)),
        });
        let minimum = options.window_min_size.expect("a workbench minimum");
        assert!(minimum.width - px(theme::Theme::SIDEBAR) >= px(400.));
    }

    #[test]
    fn standalone_startup_preserves_attachment_errors_and_retries_the_same_target() {
        // A real file stands in for the given path, so even a broken fallback
        // cannot start a local host from this test.
        let runtime = std::env::current_exe().unwrap();
        for (kind, message) in [
            (io::ErrorKind::TimedOut, "remote readiness timed out"),
            (
                io::ErrorKind::ConnectionRefused,
                "remote rejected the next try",
            ),
        ] {
            let error = load_startup_workspace(&runtime, Some("chosen-host"), |host, root, _| {
                assert_eq!(host, "chosen-host");
                assert_eq!(root, runtime);
                Err(io::Error::new(kind, message))
            })
            .expect_err("startup must report the attach error to the caller");
            assert_eq!(error.kind(), kind);
            assert_eq!(error.to_string(), message);
        }
    }

    #[test]
    fn native_words_expose_all_keys_with_english_translations() {
        for key in [
            "copied_error",
            "spoken_sep",
            "notify_needs_app",
            "notify_allowed",
            "notify_denied",
        ] {
            let c_key = std::ffi::CString::new(key).unwrap();
            let ptr = unsafe { fibo_native_word(c_key.as_ptr()) };
            assert!(!ptr.is_null(), "missing native word key {key}");
            let value = unsafe { std::ffi::CStr::from_ptr(ptr) }.to_str().unwrap();
            assert!(!value.is_empty(), "empty native word key {key}");
        }
        assert!(unsafe { fibo_native_word(std::ptr::null()) }.is_null());
        for zh in [
            "已复制错误",
            "，",
            "系统通知需要从 Fibo.app 启动",
            "系统通知已允许",
            "系统未允许通知，请在系统设置中手动打开 Fibo 通知；工作台列表仍可使用",
        ] {
            assert!(
                fibo_core::i18n::english(zh).is_some(),
                "missing English translation for {zh}"
            );
        }
    }
}
