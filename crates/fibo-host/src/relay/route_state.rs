//! Cached, failure-safe readers for `remote-devices.json` and `remote-routes-revoked`, plus
//! atomic owner-file claiming so relay reconnects and periodic rechecks never wipe revocations.
use fibo_host::devices::{self, Device};
use fibo_remote::{secure::Code, wire};
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Which process on this machine last dialed the relay for this runtime. Written before each
/// dial, so when the relay pushes one off (4000) it can tell a newer process here (a host
/// restarted beside an old child, say) from a connection elsewhere: the first it leaves to,
/// as it always did, the second it takes the code back from later.
fn owner_file(socket: &Path) -> PathBuf {
    socket.with_file_name("remote-relay.owner")
}

/// Atomically writes this process's PID to `remote-relay.owner` via temp file + rename.
pub(super) fn claim(socket: &Path) {
    let _ = fibo_platform::fs::write_atomic(
        &owner_file(socket),
        std::process::id().to_string().as_bytes(),
    );
}

/// Whether another live process on this machine dialed after this one. A build before 11-09
/// writes no owner: replaced by one, this process takes the code back in `REPLACED_WAIT`
/// and that build, on its 4000, leaves for good.
pub(in crate::relay) fn taken_here(socket: &Path) -> bool {
    std::fs::read_to_string(owner_file(socket))
        .ok()
        .and_then(|t| t.trim().parse::<u32>().ok())
        .is_some_and(|pid| pid != std::process::id() && fibo_platform::process::exists(pid as i32))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FileStamp {
    Missing,
    Present {
        modified: SystemTime,
        len: u64,
        id: Option<fibo_platform::fs::FileId>,
    },
}

/// Captures `(mtime, size, file_id)` for a state file, distinguishing genuinely absent files
/// from dangling symlinks or unreadable metadata.
fn file_stamp(path: &Path) -> io::Result<FileStamp> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(FileStamp::Missing),
        Err(e) => Err(e),
        Ok(_) => {
            let meta = std::fs::metadata(path)?;
            Ok(FileStamp::Present {
                modified: meta.modified()?,
                len: meta.len(),
                id: fibo_platform::fs::file_id(path, &meta).ok(),
            })
        }
    }
}

/// The paired devices, read again only when their file changed.
#[derive(Default)]
pub(super) struct Paired {
    pub(super) stamp: Option<FileStamp>,
    pub(super) devices: Vec<Device>,
}

impl Paired {
    pub(super) fn load(&mut self, socket: &Path) -> io::Result<&[Device]> {
        let path = socket.with_file_name("remote-devices.json");
        let stamp = file_stamp(&path)?;
        if self.stamp.as_ref() != Some(&stamp) {
            // A broken read cannot confirm a revocation. Keep the last successful
            // snapshot and retry the read at the next check.
            self.devices = devices::load_for_update(socket)?;
            self.stamp = Some(stamp);
        }
        Ok(&self.devices)
    }
}

/// Revoked route hashes (`remote-routes-revoked`), strictly parsed and cached by mtime/size/id.
/// Any read failure or malformed line returns `Err` without clearing the last valid snapshot.
#[derive(Default)]
pub(super) struct Revoked {
    stamp: Option<FileStamp>,
    hashes: Vec<String>,
    #[cfg(test)]
    reads: usize,
}

impl Revoked {
    pub(super) fn load(&mut self, socket: &Path) -> io::Result<&[String]> {
        let path = socket.with_file_name("remote-routes-revoked");
        let stamp = file_stamp(&path)?;
        if self.stamp.as_ref() == Some(&stamp) {
            return Ok(&self.hashes);
        }
        #[cfg(test)]
        {
            self.reads += 1;
        }
        if stamp == FileStamp::Missing {
            self.hashes.clear();
            self.stamp = Some(FileStamp::Missing);
            return Ok(&self.hashes);
        }
        let text = std::fs::read_to_string(&path)?;
        let parsed: Vec<String> = text
            .lines()
            .map(|line| {
                if wire::is_token_hash(line) {
                    Ok(line.to_owned())
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "invalid token hash in {}",
                            path.file_name()
                                .map(|n| n.to_string_lossy())
                                .unwrap_or_default()
                        ),
                    ))
                }
            })
            .collect::<io::Result<_>>()?;
        self.hashes = parsed;
        self.stamp = Some(stamp);
        Ok(&self.hashes)
    }

    #[cfg(test)]
    pub(super) fn reads(&self) -> usize {
        self.reads
    }

    #[cfg(test)]
    pub(super) fn cached(&self) -> &[String] {
        &self.hashes
    }
}

pub(super) type RoutePair = (Vec<String>, Vec<String>);

/// A revocation is published only once the device table no longer contains its route.
pub(super) fn combine_routes(paired: &[Device], revoked: &[String]) -> RoutePair {
    let mut revoked = revoked.to_vec();
    if !revoked.is_empty() {
        let paired_routes: HashSet<_> = paired.iter().filter_map(Device::route_hash).collect();
        revoked.retain(|route| !paired_routes.contains(route));
        let older = revoked.len().saturating_sub(wire::MAX_ROUTES);
        revoked.drain(..older);
    }
    (devices::routes(paired), revoked)
}

/// Combined cache for paired devices and revoked routes across reconnects and 1s rechecks.
#[derive(Default)]
pub(super) struct RouteCache {
    paired: Paired,
    revoked: Revoked,
    last_valid: Option<RoutePair>,
    last_error: Option<String>,
    /// The machine code's token hash this process registers with, and its file as last read.
    code: Option<String>,
    code_stamp: Option<FileStamp>,
}

impl RouteCache {
    pub(super) fn registered_as(&mut self, code: &Code) {
        self.code = Some(wire::token_hash(&code.token()));
        self.code_stamp = None;
    }

    /// Whether another code than the registered one is saved now. A file that is missing or
    /// cannot be read says nothing, and is looked at again at the next check.
    pub(super) fn code_replaced(&mut self, socket: &Path) -> bool {
        let Some(registered) = &self.code else {
            return false;
        };
        let Ok(stamp) = file_stamp(&devices::code_file(socket)) else {
            return false;
        };
        if self.code_stamp.as_ref() == Some(&stamp) {
            return false;
        }
        let Ok(Some(saved)) = devices::saved_code(socket) else {
            return false;
        };
        if wire::token_hash(&saved.token()) != *registered {
            return true;
        }
        self.code_stamp = Some(stamp);
        false
    }

    pub(super) fn load_paired(&mut self, socket: &Path) -> io::Result<&[Device]> {
        self.paired.load(socket)
    }

    pub(super) fn paired_devices(&self) -> &[Device] {
        &self.paired.devices
    }

    /// Loads both paired devices and revoked routes strictly, updating `last_valid` on success.
    pub(super) fn load_routes(&mut self, socket: &Path) -> io::Result<RoutePair> {
        let paired = self.paired.load(socket)?;
        let revoked = self.revoked.load(socket)?;
        let routes = combine_routes(paired, revoked);
        self.last_valid = Some(routes.clone());
        self.last_error = None;
        Ok(routes)
    }

    /// Refreshes both files for a periodic recheck: returns `(paired_read_ok, routes_result)`
    /// so an unreadable `remote-routes-revoked` skips route publication without blocking
    /// session drops when `remote-devices.json` itself was readable.
    pub(super) fn refresh_status(&mut self, socket: &Path) -> (bool, io::Result<RoutePair>) {
        if let Err(e) = self.paired.load(socket) {
            return (false, Err(e));
        }
        let revoked = match self.revoked.load(socket) {
            Ok(revoked) => revoked,
            Err(e) => return (true, Err(e)),
        };
        let routes = combine_routes(&self.paired.devices, revoked);
        self.last_valid = Some(routes.clone());
        self.last_error = None;
        (true, Ok(routes))
    }

    pub(super) fn last_valid(&self) -> Option<RoutePair> {
        self.last_valid.clone()
    }

    pub(super) fn log_error(&mut self, err: &io::Error) {
        let msg = err.to_string();
        if self.last_error.as_deref() != Some(msg.as_str()) {
            log::warn!("读取配对或撤销路由失败，保留上次有效列表：{msg:?}");
            self.last_error = Some(msg);
        }
    }
}

/// Why an open session ends before the phone leaves; each has its own close code, since
/// the phone does something different for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dropped {
    /// No longer paired: only a new pairing helps.
    Unpaired,
    /// "Disconnect" on the computer: still paired, may come back.
    Kicked,
    /// A new role: connecting again gives it.
    RoleChanged,
    /// Opened but never finished its handshake within HANDSHAKE_LIMIT.
    Handshake,
}

impl Dropped {
    pub(super) fn close(self) -> (u16, &'static str) {
        match self {
            Dropped::Unpaired => (fibo_remote::close::UNPAIRED, "unpaired"),
            Dropped::Kicked => (fibo_remote::close::KICKED, "disconnected"),
            Dropped::RoleChanged => (fibo_remote::close::ROLE_CHANGED, "role changed"),
            // A plain close (the relay passes only 1000 and 3000–4999 on): a real phone
            // that was merely slow retries later.
            Dropped::Handshake => (1000, "handshake timeout"),
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Dropped::Unpaired => t!("被取消配对"),
            Dropped::Kicked => t!("被电脑断开"),
            Dropped::RoleChanged => t!("改了权限，断开等它重连"),
            Dropped::Handshake => t!("没在时限内完成握手，已断开"),
        }
    }
}

/// Whether a session the device opened at `since` (ms) with `role` must end now.
pub(super) fn dropped(
    now: &[Device],
    device: &str,
    role: devices::Role,
    since: u64,
) -> Option<Dropped> {
    let Some(d) = now.iter().find(|d| d.id == device) else {
        return Some(Dropped::Unpaired);
    };
    if d.pairing_expired(devices::now()) {
        Some(Dropped::Unpaired)
    } else if d.kicked >= since {
        Some(Dropped::Kicked)
    } else if d.role != role {
        Some(Dropped::RoleChanged)
    } else {
        None
    }
}

/// `name`'s value in a path's query, or empty.
pub(super) fn query(path: &str, name: &str) -> String {
    path.split_once('?')
        .map(|(_, q)| q)
        .unwrap_or_default()
        .split('&')
        .find_map(|kv| kv.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_default()
        .to_owned()
}
