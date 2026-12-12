//! The viewer can tolerate a partial log or a shortened hunk. A revert cannot.
//! Use the indexed opening record, never a guessed timestamp or client offsets.
use super::{incomplete, stale};
use fibo_core::content::Source;
use fibo_core::model::Agent;
use fibo_core::protocol::revert::review_id;
use fibo_core::turn_diff::Edit;
use fibo_platform::fs::{open_file_id, open_regular_nofollow, FileId};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

const MAX_LOG: u64 = 32 << 20;
const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, PartialEq, Eq)]
pub(super) struct TurnLog {
    pub agent: Agent,
    pub source: Source,
    pub key: String,
    pub shown: String,
    pub record_digest: [u8; 32],
}

#[derive(Default, Debug)]
pub(super) struct Record {
    pub original: Option<String>,
    pub edits: Vec<Edit>,
    offsets: Vec<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Stamp {
    id: FileId,
    len: u64,
    modified: SystemTime,
    digest: [u8; 32],
}

pub(super) fn unchanged(log: &TurnLog, stamp: &Stamp, check_bytes: bool) -> bool {
    let Ok(mut file) = open_regular_nofollow(Path::new(&log.source.path)) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    if meta.len() != stamp.len
        || meta.modified().ok() != Some(stamp.modified)
        || open_file_id(&file).ok() != Some(stamp.id)
    {
        return false;
    }
    if !check_bytes {
        return true;
    }
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(log.source.offset)).is_ok()
        && file.take(MAX_LOG + 1).read_to_end(&mut bytes).is_ok()
        && <[u8; 32]>::from(Sha256::digest(bytes)) == stamp.digest
}

pub(super) fn read(log: &TurnLog, cwd: &Path) -> io::Result<(Stamp, BTreeMap<String, Record>)> {
    let until = Instant::now() + TIMEOUT;
    let mut file = open_regular_nofollow(Path::new(&log.source.path))?;
    let metadata = file.metadata()?;
    let id = open_file_id(&file)?;
    let len = metadata.len();
    let start = log.source.offset;
    if id.inode != log.source.inode || len <= start || len - start > MAX_LOG {
        return Err(incomplete());
    }
    if start != 0 {
        file.seek(SeekFrom::Start(start - 1))?;
        let mut before = [0];
        file.read_exact(&mut before)?;
        if before != *b"\n" {
            return Err(incomplete());
        }
    }
    let mut bytes = Vec::new();
    file.take(MAX_LOG + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != len - start || !bytes.ends_with(b"\n") {
        return Err(incomplete());
    }
    let stamp = Stamp {
        id,
        len,
        modified: metadata.modified()?,
        digest: Sha256::digest(&bytes).into(),
    };
    if stamp.digest != log.record_digest {
        return Err(stale());
    }
    let records = parse(log, cwd, &bytes, until)?;
    if !unchanged(log, &stamp, false) {
        return Err(stale());
    }
    Ok((stamp, records))
}

fn parse(
    log: &TurnLog,
    cwd: &Path,
    bytes: &[u8],
    until: Instant,
) -> io::Result<BTreeMap<String, Record>> {
    let mut at = log.source.offset;
    let mut records = BTreeMap::<String, Record>::new();
    for raw in bytes.split_inclusive(|b| *b == b'\n') {
        if Instant::now() >= until {
            return Err(incomplete());
        }
        let value: Value = serde_json::from_slice(raw).map_err(|_| incomplete())?;
        let first = at == log.source.offset;
        let changes = crate::agents::revert::edits(log.agent, &value, first, &log.key)?;
        for (path, edit) in changes {
            let full = cwd
                .join(path)
                .into_os_string()
                .into_string()
                .map_err(|_| incomplete())?;
            let record = records.entry(full).or_default();
            if record.edits.is_empty() {
                record.original = crate::agents::revert::original(log.agent, &value);
            }
            record.edits.push(edit);
            record.offsets.push(at);
        }
        at += raw.len() as u64;
    }
    let shown: BTreeMap<_, _> = records
        .iter()
        .map(|(p, record)| (p, &record.offsets))
        .collect();
    if records.is_empty() || Instant::now() >= until || review_id(&shown) != log.shown {
        return Err(incomplete());
    }
    Ok(records)
}
