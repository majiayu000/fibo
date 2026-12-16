//! `Request::DiagnosticLogs`: this machine's logs for 导出诊断包, read by its own host so a
//! window can collect them from every computer it shows (docs/decisions/2026-12-16-logging.md
//! §8, §9). Only the logs that keep to the logging rule (ids, causes, no conversation): the
//! records holding screen lines (`program-exits.jsonl`, `screen-waits.jsonl`) stay out. Each
//! goes through `redact` before it leaves the machine.
use super::*;
use fibo_core::protocol::LogTail;
use std::io::{Read, Seek, SeekFrom};

/// In the runtime, then in the window's log folder of this account.
const HOST_LOGS: &[&str] = &[
    "host.log",
    "host.1.log",
    "hook-errors.log",
    "remote-log.jsonl",
];
const WINDOW_LOGS: &[&str] = &["app.log", "app.1.log", "crash.log"];
/// What one file may give, whatever was asked.
const MOST: u64 = 1 << 20;

pub(super) fn read(socket: &std::path::Path, bytes: u64) -> io::Result<Reply> {
    let runtime = socket.parent().unwrap_or(std::path::Path::new("."));
    let window = fibo_platform::dirs::logs();
    let places = HOST_LOGS.iter().map(|n| (*n, runtime.join(n))).chain(
        WINDOW_LOGS
            .iter()
            .filter_map(|n| Some((*n, window.as_ref()?.join(n)))),
    );
    let mut logs = Vec::new();
    for (name, path) in places {
        if let Some(text) = tail(&path, bytes.min(MOST)) {
            logs.push(LogTail {
                name: name.to_owned(),
                text: crate::redact::redact(&text).into_owned(),
            });
        }
    }
    Ok(Reply::Logs(logs))
}

/// The last `bytes` of the file from the first whole line; None when there is no file.
fn tail(path: &std::path::Path, bytes: u64) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let from = len.saturating_sub(bytes);
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut raw = Vec::new();
    file.take(bytes).read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    Some(match (from > 0, text.find('\n')) {
        (true, Some(cut)) => text[cut + 1..].to_owned(),
        _ => text.into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tail_starts_at_a_line_and_secrets_stay_home() {
        let dir = std::env::temp_dir().join(format!("fibo-diag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut text = String::new();
        for i in 0..100 {
            text.push_str(&format!("line {i}\n"));
        }
        text.push_str("token ghp_0123456789abcdefghijABCDEFGHIJ012345 leaked\n");
        std::fs::write(dir.join("host.log"), &text).unwrap();
        let Reply::Logs(logs) = read(&dir.join("workbench.sock"), 120).unwrap() else {
            panic!("not logs");
        };
        let host = logs.iter().find(|l| l.name == "host.log").unwrap();
        assert!(host.text.starts_with("line "), "{:?}", host.text);
        assert!(!host.text.contains("ghp_0123456789"), "{}", host.text);
        assert!(
            !logs.iter().any(|l| l.name == "hook-errors.log"),
            "no file, no entry"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
