//! A log whose modification time moved without a byte changing. Claude Code does this to
//! an idle conversation's log about once an hour, from when its process started (12-03:
//! twenty logs watched, each equal byte for byte after its touch). At equal length a new
//! time alone read as a rewrite (8cc8f2c7): the whole log was parsed again, its chat got a
//! new generation, and the conversation's 最后动静 became the touch, so a turn done hours
//! ago showed as 刚刚. A digest of every byte read tells a touch from a rewrite, wherever
//! the rewrite falls; it is carried forward as lines are read and costs no extra read.
use super::*;

const START: u64 = 0xcbf2_9ce4_8422_2325;
const PRIME: u64 = 0x0100_0000_01b3;

pub(super) const SCHEMA: &str =
    "CREATE TABLE IF NOT EXISTS log_digest(path TEXT PRIMARY KEY,digest INTEGER,seen INTEGER);";

/// FNV-1a over a log from its first byte: `None` for a log whose reading skipped part of
/// it (a first read of a long log reads only its head and tail).
pub(super) fn begin(offset: u64, carried: Option<i64>) -> Option<u64> {
    if offset == 0 {
        Some(START)
    } else {
        carried.map(|d| d as u64)
    }
}

pub(super) fn add(digest: &mut Option<u64>, bytes: &[u8]) {
    if let Some(d) = digest {
        for b in bytes {
            *d = (*d ^ u64::from(*b)).wrapping_mul(PRIME);
        }
    }
}

/// Whether a log of the same file and length whose time moved still holds every byte it
/// held when read. A cursor with no digest, or a log that cannot be read, is not known to.
pub(super) fn only_touched(path: &Path, c: &Cursor, counts: &mut IoCounts) -> io::Result<bool> {
    let Some(expected) = c.digest else {
        return Ok(false);
    };
    counts.opens += 1;
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Ok(false),
        Err(e) => return Err(e),
    };
    let mut digest = Some(START);
    let mut left = c.offset;
    let mut buffer = vec![0u8; 64 * 1024];
    while left > 0 {
        let want = (left as usize).min(buffer.len());
        let n = file.read(&mut buffer[..want])?;
        if n == 0 {
            return Ok(false);
        }
        counts.bytes += n as u64;
        add(&mut digest, &buffer[..n]);
        left -= n as u64;
    }
    Ok(digest == Some(expected as u64))
}

/// When the conversation last moved, for a log whose time moved without an append: its
/// newest record, never later than the time it is known by. A log whose records carry
/// no time keeps that time.
pub(super) fn activity(known: u64, newest_record: u64) -> u64 {
    if newest_record > 0 {
        newest_record.min(known)
    } else {
        known
    }
}

pub(super) fn write(db: &Connection, key: &str, c: &Cursor) -> io::Result<()> {
    let seen = c.seen.map(i64::try_from).transpose().map_err(err)?;
    db.prepare_cached(
        "INSERT INTO log_digest VALUES(?1,?2,?3)
         ON CONFLICT(path) DO UPDATE SET digest=excluded.digest,seen=excluded.seen",
    )
    .map_err(err)?
    .execute(params![key, c.digest, seen])
    .map_err(err)?;
    Ok(())
}
