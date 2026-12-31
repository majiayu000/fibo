//! Where `fibo remote` logs (docs/decisions/2026-12-16-logging.md).
use fibo_platform::log_file::{init, Sink, Stderr};
use std::io::Write;
use std::path::Path;

pub fn start(report: bool, socket: &Path) {
    if report {
        // Started by the host: lines go straight to its log under this process's pid, and
        // stderr stays the pipe the host reads this worker's last words from.
        if let Err(e) = init(Sink::File {
            path: &socket.with_file_name("host.log"),
            stderr: Stderr::Keep,
        }) {
            let _ = writeln!(std::io::stderr(), "fibo: host.log: {e}");
        }
        // The host's own choice, read the same way: it does not tell a running worker.
        fibo_core::verbose_log::apply(fibo_core::verbose_log::saved());
    } else {
        // Run by hand: what it connects to and who comes and goes is what one watches for.
        let _ = init(Sink::Stderr(log::LevelFilter::Info));
    }
}
