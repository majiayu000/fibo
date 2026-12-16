//! The window's log (docs/decisions/2026-12-16-logging.md §2): `app.log` in this account's
//! log folder (`fibo_platform::dirs::logs`), beside `crash.log`. GPUI writes through the same
//! `log` interface, so its warnings land here too; before 12-17 no logger was installed and
//! they went nowhere. Opened before anything else runs, so a panic's backtrace is in it.
use fibo_platform::log_file::{Sink, Stderr, init};

pub fn start() {
    let Some(dir) = fibo_platform::dirs::logs() else {
        return;
    };
    let opened = std::fs::create_dir_all(&dir).and_then(|()| {
        init(Sink::File {
            path: &dir.join("app.log"),
            stderr: Stderr::Join,
        })
    });
    if let Err(e) = opened {
        eprintln!("Fibo: app.log: {e}");
    }
    fibo_core::verbose_log::apply(fibo_core::verbose_log::saved());
}
