//! The window's log (docs/decisions/2026-12-16-logging.md §2): `app.log` in this account's
//! log folder (`fibo_platform::dirs::logs`), beside `crash.log`. GPUI writes through the same
//! `log` interface, so its warnings land here too; before 12-17 no logger was installed and
//! they went nowhere. Opened before anything else runs, so a panic's backtrace is in it.
use fibo_platform::log_file::{Sink, Stderr, init};
use std::path::{Path, PathBuf};

/// Runs before anything else; `FIBO_LOG` is adopted as `MOORING_LOG` before it is read.
pub fn start() {
    let Some(dir) = fibo_platform::dirs::logs() else {
        let _ = init(Sink::Stderr(log::LevelFilter::Warn));
        return;
    };
    // A folder that cannot be made still gets the logger: `init` falls back to stderr when
    // the file does not open, so what goes wrong next is not lost too.
    let made = std::fs::create_dir_all(&dir);
    let opened = init(Sink::File {
        path: &dir.join("app.log"),
        stderr: Stderr::Join,
    });
    if let Err(e) = made.and(opened) {
        eprintln!("Fibo: app.log: {e}");
    }
    fibo_core::verbose_log::apply(fibo_core::verbose_log::saved());
}

/// 详细日志 is this machine's choice: told to this machine's host, whichever computer the
/// window (or its settings) shows. `window` is the socket of the host the window works; an
/// attached one's is a forward to another machine, so the default runtime is used instead.
pub fn tell_own_host(window: &Path, on: bool) {
    let own: Option<PathBuf> = match window.parent() {
        Some(root) if !crate::attach::Host::of(root).attached() => Some(window.to_path_buf()),
        _ => fibo_platform::dirs::home()
            .map(|home| fibo_core::legacy::runtime_dir(&home).join("workbench.sock")),
    };
    let Some(own) = own else {
        return;
    };
    let request = fibo_core::protocol::Request::VerboseLog { on };
    std::thread::spawn(move || {
        // A host that is not running reads the file when it starts.
        if let Err(e) = fibo_core::protocol::rpc(&own, &request) {
            log::info!("detailed logging not told to the host: {e}");
        }
    });
}
