use super::{hashes_for_update, write_private, Device};
use fibo_remote::wire;
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

pub(super) fn revoked_file(socket: &Path) -> PathBuf {
    socket.with_file_name("remote-routes-revoked")
}

/// Stored revoke route hashes, newest last. A record can precede its device-table commit.
pub fn revoked(socket: &Path) -> Vec<String> {
    std::fs::read_to_string(revoked_file(socket))
        .unwrap_or_default()
        .lines()
        .filter(|l| wire::is_token_hash(l))
        .map(str::to_owned)
        .collect()
}

/// Stages revoke records before saving the device table that commits them. Keep the
/// history of already removed devices even if this save is followed by a failed commit.
pub(super) fn stage_revocations(
    socket: &Path,
    remaining: &[Device],
    removing: &[Device],
) -> io::Result<()> {
    let preparing: Vec<_> = removing.iter().filter_map(Device::route_hash).collect();
    let paired: HashSet<_> = remaining
        .iter()
        .filter_map(Device::route_hash)
        .chain(preparing.iter().cloned())
        .collect();
    let path = revoked_file(socket);
    let mut list = hashes_for_update(&path)?;
    let mut excess = list
        .iter()
        .filter(|route| !paired.contains(*route))
        .count()
        .saturating_sub(wire::MAX_ROUTES);
    list.retain(|route| {
        if preparing.contains(route) {
            return false;
        }
        if excess > 0 && !paired.contains(route) {
            excess -= 1;
            return false;
        }
        true
    });
    list.extend(preparing);
    write_private(&path, list.join("\n").as_bytes())
}
