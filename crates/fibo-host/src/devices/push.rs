//! The private pairing file owns subscriptions. Removing the pairing removes its
//! token atomically, and a late invalid-token receipt cannot revoke a new registration.
use super::{load_for_update, lock, now_ms, save, Device, Kind, Role};
use fibo_remote::ops::push::Enrollment;
use serde::{Deserialize, Serialize};
use std::{io, path::Path};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Subscription {
    pub preferences: Enrollment,
    pub relay: String,
    /// Rotates on any changed subscription, including opt-out followed by opt-in.
    pub revision: String,
}

fn denied() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "push pairing unavailable")
}

pub fn eligible(d: &Device, at_ms: u64) -> bool {
    d.kind == Kind::Phone
        && d.pairing_expires.is_none()
        && !d.cooling(at_ms)
        && d.key().is_some()
        && d.route_hash().is_some()
}

/// Return the exact retired registration so canceling its queued deliveries cannot
/// accidentally cancel a later grant for the same device on another connection.
pub fn update(
    socket: &Path,
    device: &str,
    role: Role,
    session_epoch: &mut String,
    enable: Option<(Enrollment, &str)>,
) -> io::Result<Option<String>> {
    let _held = lock(socket)?;
    let mut devices = load_for_update(socket)?;
    let phone = devices
        .iter_mut()
        .find(|d| d.id == device && d.role == role && eligible(d, now_ms()))
        .ok_or_else(denied)?;
    // An older channel must not revive a stopped subscription or delete a newer
    // grant. It may still observe that the requested stop is already complete.
    if phone.push_epoch != *session_epoch {
        return if enable.is_none() && phone.push.is_none() {
            Ok(None)
        } else {
            Err(denied())
        };
    }
    let previous = phone.push.as_ref().map(|p| p.revision.clone());
    phone.push = match enable {
        Some((preferences, relay)) => {
            if !preferences.valid()
                || !fibo_remote::link::Link::websocket_base(relay)
                    .is_ok_and(|base| base.starts_with("wss://"))
            {
                return Err(denied());
            }
            if let Some(p) = phone.push.as_mut().filter(|p| p.preferences == preferences) {
                if p.relay != relay {
                    // A new path alone does not invalidate an alert or claim on this pairing.
                    p.relay = relay.to_owned();
                    save(socket, &devices)?;
                }
                return Ok(None);
            }
            Some(Subscription {
                preferences,
                relay: relay.to_owned(),
                revision: uuid::Uuid::new_v4().simple().to_string(),
            })
        }
        None => None,
    };
    // Fence queued writes from the old connection, even before the first enrollment.
    let next = uuid::Uuid::new_v4().simple().to_string();
    phone.push_epoch.clone_from(&next);
    save(socket, &devices)?;
    *session_epoch = next;
    Ok(previous)
}

pub fn lookup(socket: &Path, device: &str, revision: &str) -> io::Result<Device> {
    load_for_update(socket)?
        .into_iter()
        .find(|d| {
            d.id == device
                && eligible(d, now_ms())
                && d.push
                    .as_ref()
                    .is_some_and(|p| p.revision == revision && p.preferences.valid())
        })
        .ok_or_else(denied)
}

pub fn invalidate(socket: &Path, device: &str, revision: &str) -> io::Result<()> {
    let _held = lock(socket)?;
    let mut devices = load_for_update(socket)?;
    if let Some(phone) = devices
        .iter_mut()
        .find(|d| d.id == device && d.push.as_ref().is_some_and(|p| p.revision == revision))
    {
        phone.push = None;
        save(socket, &devices)?;
    }
    Ok(())
}
