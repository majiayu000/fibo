//! Cached, incremental `last_seen` reader over `remote-log.1.jsonl` + `remote-log.jsonl`.
//! Avoids re-reading and parsing up to 8 MiB of JSONL on every status refresh.
use super::{log_file, previous};
use fibo_platform::fs::FileId;
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

const MAX_CACHED_SOCKETS: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    file_id: FileId,
    len: u64,
    modified: Option<SystemTime>,
}

struct Cached {
    prev: Option<Stamp>,
    curr: Option<Stamp>,
    /// Bytes of the current log file already parsed (always ends on a `\n` boundary).
    curr_read: u64,
    seen: HashMap<String, u64>,
    used: u64,
}

#[derive(Default)]
struct Cache {
    tick: u64,
    entries: HashMap<PathBuf, Cached>,
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);

#[cfg(test)]
static READS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(test)]
pub(super) fn read_count() -> u64 {
    READS.load(std::sync::atomic::Ordering::Relaxed)
}

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    let file_id = fibo_platform::fs::file_id(path, &meta).ok()?;
    Some(Stamp {
        file_id,
        len: meta.len(),
        modified: meta.modified().ok(),
    })
}

fn parse_line(line: &str, seen: &mut HashMap<String, u64>) {
    if !line.contains("\"connected\"") {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return;
    };
    if let (Some("connected"), Some(d), Some(at)) =
        (v["event"].as_str(), v["device"].as_str(), v["at"].as_u64())
    {
        seen.insert(d.to_owned(), at);
    }
}

/// Reads complete lines from `path` starting at `from`, returning the offset after the last
/// newline-terminated line read (so a half-written line is retried on the next call).
fn scan_file(path: &Path, from: u64, seen: &mut HashMap<String, u64>) -> u64 {
    let Ok(mut file) = File::open(path) else {
        return from;
    };
    #[cfg(test)]
    READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if from > 0 && file.seek(SeekFrom::Start(from)).is_err() {
        return from;
    }
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut pos = from;
    loop {
        line.clear();
        let Ok(n) = reader.read_line(&mut line) else {
            break;
        };
        if n == 0 {
            break;
        }
        let complete = line.ends_with('\n');
        parse_line(&line, seen);
        if complete {
            pos = pos.saturating_add(n as u64);
        } else {
            break;
        }
    }
    pos
}

/// When each device last connected, from the log.
pub fn last_seen(socket: &Path) -> HashMap<String, u64> {
    let curr_path = log_file(socket);
    let prev_path = previous(&curr_path);
    let prev_stamp = stamp(&prev_path);
    let curr_stamp = stamp(&curr_path);

    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.tick = cache.tick.wrapping_add(1);
    let tick = cache.tick;

    if let Some(entry) = cache.entries.get_mut(&curr_path) {
        entry.used = tick;
        if entry.prev == prev_stamp && entry.curr == curr_stamp {
            return entry.seen.clone();
        }
        // Incremental append on the current log while the rotated log is unchanged.
        if entry.prev == prev_stamp {
            if let (Some(old), Some(now)) = (entry.curr, curr_stamp) {
                if old.file_id == now.file_id && now.len > old.len {
                    let mut seen = entry.seen.clone();
                    let from = entry.curr_read;
                    drop(cache);
                    let next_read = scan_file(&curr_path, from, &mut seen);
                    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(entry) = cache.entries.get_mut(&curr_path) {
                        if entry.prev == prev_stamp && entry.curr == Some(old) {
                            entry.curr = curr_stamp;
                            entry.curr_read = next_read;
                            entry.seen = seen.clone();
                            entry.used = tick;
                        }
                    }
                    return seen;
                }
            }
        }
    }
    drop(cache);

    // Full streaming scan off the cache lock.
    let mut seen = HashMap::new();
    if prev_stamp.is_some() {
        scan_file(&prev_path, 0, &mut seen);
    }
    let curr_read = if curr_stamp.is_some() {
        scan_file(&curr_path, 0, &mut seen)
    } else {
        0
    };

    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.entries.len() >= MAX_CACHED_SOCKETS && !cache.entries.contains_key(&curr_path) {
        if let Some(oldest) = cache
            .entries
            .iter()
            .min_by_key(|(_, e)| e.used)
            .map(|(k, _)| k.clone())
        {
            cache.entries.remove(&oldest);
        }
    }
    cache.entries.insert(
        curr_path,
        Cached {
            prev: prev_stamp,
            curr: curr_stamp,
            curr_read,
            seen: seen.clone(),
            used: tick,
        },
    );
    seen
}
