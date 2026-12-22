//! `fibo hook` failing, kept where someone looks (docs/decisions/2026-12-16-logging.md):
//! the Agent's CLI runs it and shows its stderr to nobody, so before 12-17 a hook that could
//! not reach the host or read its payload left no trace. One line each in
//! `<runtime>/hook-errors.log`, moved aside at 1 MB; many hooks may write at once, which the
//! log file's own locking handles. The payload is never written, only which Agent and why.
use std::path::Path;

const LIMIT: u64 = 1 << 20;

pub fn record(runtime: &Path, agent: Option<&str>, error: &std::io::Error) {
    let Ok(log) = fibo_platform::log_file::FileLog::with_limit(
        &runtime.join("hook-errors.log"),
        fibo_platform::log_file::Stderr::Keep,
        LIMIT,
    ) else {
        return;
    };
    let mut why = error.to_string();
    if why.len() > 300 {
        let cut = (0..=300)
            .rev()
            .find(|&i| why.is_char_boundary(i))
            .unwrap_or(0);
        why.truncate(cut);
        why.push('…');
    }
    log.write(
        log::Level::Warn,
        "hook",
        &format!("{}: {why}", agent.unwrap_or("no --agent")),
    );
}
