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

pub fn update(
    socket: &Path,
    device: &str,
    role: Role,
    session_epoch: &mut String,
    enable: Option<(Enrollment, &str)>,
) -> io::Result<()> {
    let _held = lock(socket)?;
    let mut devices = load_for_update(socket)?;
    let phone = devices
        .iter_mut()
        .find(|d| d.id == device && d.role == role && eligible(d, now_ms()))
        .ok_or_else(denied)?;
    phone.push = match enable {
        Some((preferences, relay)) => {
            if phone.push_epoch != *session_epoch
                || !preferences.valid()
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
                return Ok(());
            }
            Some(Subscription {
                preferences,
                relay: relay.to_owned(),
                revision: uuid::Uuid::new_v4().simple().to_string(),
            })
        }
        None => {
            // Fence writes already in transit from another socket even when its first
            // enrollment has not arrived yet. Only this socket learns the new epoch.
            phone.push_epoch = uuid::Uuid::new_v4().simple().to_string();
            None
        }
    };
    let next = phone.push_epoch.clone();
    save(socket, &devices)?;
    *session_epoch = next;
    Ok(())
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
