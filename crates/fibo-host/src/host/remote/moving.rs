//! A relay replaced in the setting stays on as `moving` until the devices paired
//! before the change have confirmed a retained route or are unpaired.
//! Without it a phone that only knows the old address would never find the machine again.
use super::Config;
use crate::devices::Device;
use serde::{Deserialize, Serialize};
use std::io;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moving {
    pub relay: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// When it was replaced, in Unix seconds.
    pub since: u64,
}

/// Keep unfinished moves and routes that paired phones may still need. Removing a backup
/// without adding a new backup is an explicit removal.
pub(crate) fn after_save(
    saved: &Config,
    next: &Config,
    now: u64,
    paired: impl FnOnce() -> io::Result<bool>,
) -> io::Result<Vec<Moving>> {
    let in_use = |r: &str| r == next.relay || next.also.iter().any(|a| a.relay == r);
    let mut moving: Vec<Moving> = (saved.moving.iter())
        .filter(|m| !in_use(&m.relay))
        .cloned()
        .collect();
    let new_backup = next
        .also
        .iter()
        .any(|a| a.relay != saved.relay && !saved.also.iter().any(|old| old.relay == a.relay));
    let mut replaced = std::iter::once((&saved.relay, &saved.key))
        .chain(
            saved
                .also
                .iter()
                .filter(|_| new_backup)
                .map(|old| (&old.relay, &old.key)),
        )
        .filter(|(relay, _)| !relay.is_empty() && !in_use(relay))
        .peekable();
    if replaced.peek().is_some() && paired()? {
        for (relay, key) in replaced {
            moving.retain(|m| m.relay != *relay);
            moving.push(Moving {
                relay: relay.clone(),
                key: key.clone(),
                since: now,
            });
        }
    }
    Ok(moving)
}

/// Read as one move or a list: builds from 11-28 kept one; one is written as one, so such a
/// build still reads the file while only one move is going.
pub(crate) mod one_or_many {
    use super::Moving;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Form {
        One(Moving),
        Many(Vec<Moving>),
    }

    pub fn serialize<S: Serializer>(moving: &[Moving], s: S) -> Result<S::Ok, S::Error> {
        match moving {
            [one] => one.serialize(s),
            many => many.serialize(s),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Moving>, D::Error> {
        Ok(match Option::<Form>::deserialize(d)? {
            None => vec![],
            Some(Form::One(one)) => vec![one],
            Some(Form::Many(many)) => many,
        })
    }
}

/// Devices paired before the move without proof of a route that is still registered.
pub(crate) fn left(
    moving: &Moving,
    devices: &[Device],
    migration: Option<&str>,
    registered: &[&str],
) -> usize {
    let now = crate::devices::now();
    devices
        .iter()
        .filter(|d| d.paired <= moving.since && !d.pairing_expired(now))
        .filter(|d| migration.is_none_or(|id| !d.confirmed_relay_migration(id, registered)))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::protocol::RemoteRelay;

    fn config(relay: &str, also: &[&str]) -> Config {
        Config {
            enabled: true,
            relay: relay.into(),
            key: Some(format!("key-{relay}")),
            also: also
                .iter()
                .map(|r| RemoteRelay {
                    relay: (*r).into(),
                    key: None,
                })
                .collect(),
            moving: vec![],
            migration: None,
        }
    }

    #[test]
    fn a_replaced_main_relay_stays_until_it_is_in_use_again() {
        let a = config("https://a", &[]);
        let moved = after_save(&a, &config("https://c", &[]), 100, || Ok(true)).unwrap();
        assert_eq!(moved.len(), 1);
        assert_eq!(
            (moved[0].relay.as_str(), moved[0].since),
            ("https://a", 100)
        );
        assert_eq!(moved[0].key.as_deref(), Some("key-https://a"));
        // No phones paired: nothing to move.
        assert_eq!(
            after_save(&a, &config("https://c", &[]), 100, || Ok(false)).unwrap(),
            vec![]
        );
        // Kept as the backup, or swapped with it: still in use.
        assert_eq!(
            after_save(&a, &config("https://c", &["https://a"]), 100, || Ok(true)).unwrap(),
            vec![]
        );
        // A later save that leaves the main relay alone keeps the move going.
        let c = Config {
            moving: moved.clone(),
            ..config("https://c", &[])
        };
        assert_eq!(
            after_save(&c, &config("https://c", &["https://b"]), 200, || Ok(true)).unwrap(),
            moved
        );
        // Moving back to the old relay ends that move and starts one off C.
        let back = after_save(&c, &config("https://a", &[]), 200, || Ok(true)).unwrap();
        assert_eq!(
            back.iter().map(|m| m.relay.as_str()).collect::<Vec<_>>(),
            ["https://c"]
        );
    }

    #[test]
    fn only_a_move_requires_the_pairing_table() {
        let a = config("https://a", &[]);
        let unreadable = || Err(io::Error::new(io::ErrorKind::InvalidData, "pairing table"));
        assert!(after_save(&a, &config("https://c", &[]), 100, unreadable).is_err());
        assert!(
            after_save(&a, &config("https://c", &["https://a"]), 100, unreadable)
                .unwrap()
                .is_empty()
        );
        let a_b = config("https://a", &["https://b"]);
        assert!(after_save(&a_b, &config("https://a", &["https://c"]), 100, unreadable).is_err());
        assert!(after_save(&a_b, &config("https://a", &[]), 100, unreadable)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn a_replaced_backup_stays_for_existing_phones_with_its_original_key() {
        let mut a_b = config("https://a", &["https://b"]);
        a_b.also[0].key = Some("backup-key".into());
        let a_c = config("https://a", &["https://c"]);
        assert_eq!(
            after_save(&a_b, &a_c, 100, || Ok(true)).unwrap(),
            [Moving {
                relay: "https://b".into(),
                key: Some("backup-key".into()),
                since: 100,
            }]
        );
        assert!(after_save(&a_b, &a_c, 100, || Ok(false))
            .unwrap()
            .is_empty());
        for unchanged in [
            config("https://a", &["https://b", "https://c"]),
            config("https://b", &["https://a"]),
        ] {
            assert!(
                after_save(&a_b, &unchanged, 100, || panic!("no route replaced"))
                    .unwrap()
                    .is_empty()
            );
        }
    }

    /// PR 675 review: A→B, then B→C before a phone that knows only A came back, must keep A
    /// on, and B for phones that learned it in between.
    #[test]
    fn changing_twice_keeps_every_unfinished_move() {
        let a = config("https://a", &[]);
        let b = Config {
            moving: after_save(&a, &config("https://b", &[]), 100, || Ok(true)).unwrap(),
            ..config("https://b", &[])
        };
        let c = after_save(&b, &config("https://c", &[]), 200, || Ok(true)).unwrap();
        assert_eq!(
            c.iter()
                .map(|m| (m.relay.as_str(), m.since))
                .collect::<Vec<_>>(),
            [("https://a", 100), ("https://b", 200)]
        );
        let saved = Config {
            moving: c.clone(),
            ..config("https://c", &[])
        };
        let dialed: Vec<_> = saved.extra().into_iter().map(|r| r.relay).collect();
        assert_eq!(dialed, ["https://a", "https://b"]);
    }

    #[test]
    fn one_move_is_written_as_one_and_either_form_is_read() {
        let one = Config {
            moving: after_save(
                &config("https://a", &[]),
                &config("https://b", &[]),
                100,
                || Ok(true),
            )
            .unwrap(),
            ..config("https://b", &[])
        };
        let json = serde_json::to_value(&one).unwrap();
        assert!(json["moving"].is_object(), "{json}");
        assert_eq!(serde_json::from_value::<Config>(json).unwrap(), one);
        let two = Config {
            moving: after_save(&one, &config("https://c", &[]), 200, || Ok(true)).unwrap(),
            ..config("https://c", &[])
        };
        let json = serde_json::to_value(&two).unwrap();
        assert!(json["moving"].is_array(), "{json}");
        assert_eq!(serde_json::from_value::<Config>(json).unwrap(), two);
        let none = config("https://c", &[]);
        let json = serde_json::to_value(&none).unwrap();
        assert!(json.get("moving").is_none(), "{json}");
        assert_eq!(serde_json::from_value::<Config>(json).unwrap(), none);
    }

    #[test]
    fn only_current_receipts_satisfy_a_move_and_expired_links_do_not_block() {
        let device = |id: &str,
                      paired: u64,
                      migration: Option<&str>,
                      routes: &[&str],
                      expires: Option<u64>|
         -> Device {
            serde_json::from_value(serde_json::json!({
                "id": id, "name": id, "key": "", "role": "full", "paired": paired,
                "relay_migration": migration, "relay_migration_routes": routes,
                "pairing_expires": expires,
            }))
            .unwrap()
        };
        let moving = Moving {
            relay: "https://a".into(),
            key: None,
            since: 100,
        };
        let devices = [
            device("old", 100, Some("verified-routes:earlier"), &["B"], None),
            device("saved-only", 10, Some("current"), &[], None),
            device("pathless", 10, Some("verified:current"), &[], None),
            device(
                "confirmed",
                10,
                Some("verified-routes:current"),
                &["B", "C"],
                None,
            ),
            device("new", 150, None, &[], None),
            device("expired", 10, None, &[], Some(90)),
        ];
        assert_eq!(left(&moving, &devices, Some("current"), &["B"]), 3);
        assert_eq!(left(&moving, &devices[3..], Some("current"), &["C"]), 0);
        assert_eq!(left(&moving, &devices, Some("current"), &["D"]), 4);
        assert_eq!(left(&moving, &devices, None, &["B", "C"]), 4);
    }
}
