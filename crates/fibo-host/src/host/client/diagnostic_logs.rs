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
/// Read before the part kept, so a secret that starts above the cut (a private key's
/// BEGIN line) is still seen whole by `redact` and its rest does not slip out.
const MARGIN: u64 = 64 << 10;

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
        let keep = bytes.min(MOST);
        if let Some(text) = tail(&path, keep + MARGIN) {
            let clean = crate::redact::redact(&text);
            logs.push(LogTail {
                name: name.to_owned(),
                text: last_lines(&clean, keep).to_owned(),
            });
        }
    }
    Ok(Reply::Logs(logs))
}

/// At most the last `bytes` of `text`, from the start of a line.
fn last_lines(text: &str, bytes: u64) -> &str {
    let Some(mut from) = text.len().checked_sub(bytes as usize) else {
        return text;
    };
    while !text.is_char_boundary(from) {
        from += 1;
    }
    match text[from..].find('\n') {
        Some(cut) => &text[from + cut + 1..],
        None => "",
    }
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

    /// The cut falls inside a private key: its BEGIN line is above what is kept.
    #[test]
    fn a_key_cut_by_the_tail_is_still_taken_out() {
        let dir = std::env::temp_dir().join(format!("fibo-diag-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let body = "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVphYmNkZWZnaGlqa2xtbm9wcXJzdHV2d3h5ejAxMjM0\n";
        let text = format!(
            "before\n-----BEGIN OPENSSH PRIVATE KEY-----\n{}-----END OPENSSH PRIVATE KEY-----\nafter 1\nafter 2\n",
            body.repeat(20)
        );
        std::fs::write(dir.join("host.log"), &text).unwrap();
        let Reply::Logs(logs) = read(&dir.join("workbench.sock"), 400).unwrap() else {
            panic!("not logs");
        };
        let host = &logs.iter().find(|l| l.name == "host.log").unwrap().text;
        assert!(host.ends_with("after 2\n"), "{host}");
        assert!(!host.contains("QUJDREVG"), "key material left: {host}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
