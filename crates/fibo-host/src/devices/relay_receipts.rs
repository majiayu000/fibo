//! Per-device proof of retained relay routes.
use super::{load_for_update, lock, save, Device, Kind};
use std::io;
use std::path::Path;

// Older hosts cannot use these receipts without checking the paths that were proven.
const VERIFIED_RELAY_PATHS: &str = "verified-routes:";

impl Device {
    fn relay_migration_matches(&self, migration: &str) -> bool {
        self.relay_migration
            .as_deref()
            .and_then(|receipt| receipt.strip_prefix(VERIFIED_RELAY_PATHS))
            == Some(migration)
    }

    pub(crate) fn confirmed_relay_migration(&self, migration: &str, registered: &[&str]) -> bool {
        self.relay_migration_matches(migration)
            && self
                .relay_migration_routes
                .iter()
                .any(|r| registered.contains(&r.as_str()))
    }
}

pub(crate) fn relay_learned(
    socket: &Path,
    id: &str,
    migration: &str,
    relay: &str,
) -> io::Result<bool> {
    let _held = lock(socket)?;
    let mut devices = load_for_update(socket)?;
    let device = devices
        .iter_mut()
        .find(|d| d.id == id && d.kind == Kind::Phone)
        .ok_or_else(|| io::Error::other("phone no longer paired"))?;
    if !device.relay_migration_matches(migration) {
        device.relay_migration = Some(format!("{VERIFIED_RELAY_PATHS}{migration}"));
        device.relay_migration_routes.clear();
    }
    if device.relay_migration_routes.iter().any(|r| r == relay) {
        return Ok(false);
    }
    device.relay_migration_routes.push(relay.to_owned());
    save(socket, &devices)?;
    Ok(true)
}
