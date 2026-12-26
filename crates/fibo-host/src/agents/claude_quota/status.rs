//! Claude Code runs this as its status line. It keeps the account's limits when the payload
//! carries them (API-key sign-ins and the first render of a session have none), merged with
//! what other conversations said (`limits`), and each conversation's own copy for how full
//! its context is, then hands the same payload to the status line set before, which prints
//! as ever. A reading it can't save must not cost the user that line.
use fibo_platform::fs::{create_private_dir, write_private};
use serde_json::Value;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::heard;
use super::limits::WINDOWS;

/// A conversation not heard from for this long no longer needs its reading.
const CONTEXTS_KEPT_FOR: Duration = Duration::from_secs(7 * 86_400);

pub(super) fn run(data: std::path::PathBuf) -> io::Result<()> {
    let mut payload = Vec::new();
    io::stdin().read_to_end(&mut payload)?;
    if let Ok(doc) = serde_json::from_slice::<Value>(&payload) {
        let _ = save(&data, &payload, &doc);
    }
    hand_on(&data, &payload);
    Ok(())
}

fn save(data: &Path, payload: &[u8], doc: &Value) -> io::Result<()> {
    let limits = &doc["rate_limits"];
    if WINDOWS.iter().any(|w| limits.get(w).is_some()) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        // Do the bounded transcript read outside the shared snapshot lock.
        let request_ms = super::request::millis(doc, now);
        let asked = request_ms
            .map(|ms| ms / 1000)
            .or_else(|| heard::asked_at(doc, now));
        // Atomic replacement alone cannot prevent two callbacks merging against
        // the same old snapshot and the older reading finishing last.
        let lock = fibo_platform::fs::lock_file(&data.join("statusline.lock"))?;
        lock.lock()?;
        let file = data.join("statusline.json");
        let old = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        let old_limits = old.as_ref().and_then(|o| o.get("rate_limits"));
        // Written by a build that kept no time: when it was written is what it said.
        let before = old.as_ref().filter(|_| old_limits.is_some()).and_then(|o| {
            o[heard::KEY].as_u64().or_else(|| {
                let at = std::fs::metadata(&file).and_then(|m| m.modified()).ok()?;
                Some(at.duration_since(UNIX_EPOCH).ok()?.as_secs())
            })
        });
        let merged = super::limits::merge(old_limits, limits, before, asked, request_ms);
        let changed = WINDOWS
            .iter()
            .any(|w| old_limits.and_then(|o| o.get(w)) != merged.get(w));
        if changed || old.as_ref().is_some_and(|o| o[heard::KEY].is_null()) {
            let mut kept = doc.clone();
            kept["rate_limits"] = merged;
            kept[heard::KEY] =
                heard::heard_at(before, asked.filter(|_| changed), changed, now).into();
            write_private(&file, &serde_json::to_vec(&kept)?)?;
        }
    }
    if let (Some(id), true) = (
        doc["session_id"].as_str().filter(|id| plain_id(id)),
        doc.get("context_window").is_some(),
    ) {
        let contexts = data.join("contexts");
        create_private_dir(&contexts)?;
        let file = contexts.join(format!("{id}.json"));
        // One this session has not written yet clears out the old.
        if !file.exists() {
            forget_old(&contexts);
        }
        write_private(&file, payload)?;
    }
    Ok(())
}

/// An id that can't leave the folder or read as anything but a name.
fn plain_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn forget_old(contexts: &Path) {
    let Ok(entries) = std::fs::read_dir(contexts) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let old = (entry.metadata().and_then(|m| m.modified()).ok())
            .and_then(|at| now.duration_since(at).ok())
            .is_some_and(|age| age > CONTEXTS_KEPT_FOR);
        if old && path.extension().is_some_and(|e| e == "json") {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// `original.sh` is the user's own command line, kept by `setup`; a shell is what it is for.
fn hand_on(data: &Path, payload: &[u8]) {
    let original = data.join("original.sh");
    if std::fs::metadata(&original).map_or(true, |m| m.len() == 0) {
        return;
    }
    let mut command = Command::new(fibo_platform::shell::sh());
    fibo_platform::process::no_console(&mut command);
    let Ok(mut child) = command.arg(&original).stdin(Stdio::piped()).spawn() else {
        return;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload);
    }
    let _ = child.wait();
}
