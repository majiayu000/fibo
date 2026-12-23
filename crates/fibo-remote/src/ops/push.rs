//! Optional phone notifications. The only text sent over the relay is chosen by
//! the relay from an enum. Approval details and the one-use claim stay inside Noise.
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ExpoToken(String);

impl std::fmt::Debug for ExpoToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ExpoToken(..)")
    }
}

impl ExpoToken {
    pub fn valid(&self) -> bool {
        self.0
            .strip_prefix("ExponentPushToken[")
            .or_else(|| self.0.strip_prefix("ExpoPushToken["))
            .and_then(|rest| rest.strip_suffix(']'))
            .is_some_and(|id| {
                (8..=256).contains(&id.len())
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            })
    }
}

pub fn valid_project(project: &str) -> bool {
    project.len() == 36
        && project.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

pub fn valid_notice(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Zh,
    En,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Approval,
    Waiting,
    Error,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub approval: bool,
    pub waiting: bool,
    pub error: bool,
    pub done: bool,
    pub quiet: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enrollment {
    pub project: String,
    pub token: ExpoToken,
    pub notify: Preferences,
    pub utc_offset: i16,
    pub language: Language,
}

impl Enrollment {
    pub fn valid(&self) -> bool {
        valid_project(&self.project)
            && self.token.valid()
            && (-720..=840).contains(&self.utc_offset)
    }

    /// A 稍后提醒 that ran out. You asked for this one yourself, so it needs no switch of its
    /// own and not 等你验收, off until someone turns it on: any alert about a conversation that
    /// is yours to look at will do. Quiet hours hold as for the rest; it is not kept for later.
    pub fn accepts_reminder(&self, now: u64) -> bool {
        [Kind::Waiting, Kind::Error, Kind::Done]
            .into_iter()
            .any(|kind| self.accepts(kind, now))
    }

    pub fn accepts(&self, kind: Kind, now: u64) -> bool {
        if kind == Kind::Approval {
            return self.notify.approval;
        }
        let minute = ((now / 60 % 1440) as i16 + self.utc_offset).rem_euclid(1440);
        if self.notify.quiet && !(8 * 60..23 * 60).contains(&minute) {
            return false;
        }
        match kind {
            Kind::Waiting => self.notify.waiting,
            Kind::Error => self.notify.error,
            Kind::Done => self.notify.done,
            Kind::Approval => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Open,
    AllowOnce,
}

/// A notification contains no URL, custom text, terminal or stable session identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delivery {
    pub route: String,
    pub project: String,
    pub token: ExpoToken,
    pub notice: String,
    pub proof: String,
    pub expires: u64,
    pub kind: Kind,
    pub language: Language,
    pub allow_once: bool,
}

pub const TTL: u64 = 300;

impl Delivery {
    pub fn valid(&self, project: &str, now: u64) -> bool {
        self.project == project
            && valid_project(project)
            && self.token.valid()
            && crate::wire::is_token_hash(&self.route)
            && valid_notice(&self.notice)
            && crate::wire::is_token_hash(&self.proof)
            && self.expires > now
            && self.expires.saturating_sub(now) <= TTL
            && (!self.allow_once || self.kind == Kind::Approval)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::{Op, Request};
    use crate::role::Role;
    use crate::wire::{relay_too_old, Frame, MIN_RELAY, PROTOCOL};
    use serde_json::json;

    fn enrolled() -> Enrollment {
        Enrollment {
            project: "00000000-0000-4000-8000-000000000001".into(),
            token: ExpoToken("ExpoPushToken[fixture_only]".into()),
            notify: Preferences {
                approval: true,
                waiting: true,
                error: true,
                done: false,
                quiet: true,
            },
            utc_offset: 480,
            language: Language::Zh,
        }
    }

    #[test]
    fn enrollment_and_legacy_negotiation_keep_their_wire_contracts() {
        // A tag rename, missing field, exposed token in Debug or requiring v4 would fail.
        let request = Request {
            id: 7,
            op: Op::Push {
                enabled: true,
                enrollment: Some(enrolled()),
            },
        };
        let wire = json!({"id":7,"op":"push","enabled":true,
            "project":"00000000-0000-4000-8000-000000000001","token":"ExpoPushToken[fixture_only]",
            "notify":{"approval":true,"waiting":true,"error":true,"done":false,"quiet":true},
            "utc_offset":480,"language":"zh"});
        assert_eq!(serde_json::to_value(&request).unwrap(), wire);
        assert_eq!(serde_json::from_value::<Request>(wire).unwrap(), request);
        assert_eq!(format!("{:?}", enrolled().token), "ExpoToken(..)");
        assert_eq!((MIN_RELAY, PROTOCOL, relay_too_old(Some(3))), (3, 4, None));
        assert_eq!(
            Frame::Registered { proto: Some(3) }.to_text(),
            r#"{"t":"registered","proto":3}"#
        );
        let ready = Frame::PushReady {
            project: enrolled().project,
        };
        assert_eq!(
            ready.to_text(),
            r#"{"t":"pushready","project":"00000000-0000-4000-8000-000000000001"}"#
        );
    }

    #[test]
    fn only_answer_and_full_devices_can_request_a_one_time_answer() {
        // Treating a read-only device as an approver changes the first permission row.
        assert_eq!(
            [Role::View, Role::Answer, Role::Full]
                .map(|role| ["push", "pushopen", "pushanswer"].map(|op| role.allows(op))),
            [[true, true, false], [true, true, true], [true, true, true]]
        );
    }

    #[test]
    fn a_reminder_rings_with_review_alerts_off_but_never_in_quiet_hours() {
        let mut settings = enrolled();
        assert!(!settings.notify.done);
        // 08:00 and 23:00 on the phone's clock.
        assert_eq!(
            [0, 900].map(|m| settings.accepts_reminder(m * 60)),
            [true, false]
        );
        settings.notify.waiting = false;
        settings.notify.error = false;
        assert!(settings.notify.approval && !settings.accepts_reminder(0));
    }

    #[test]
    fn quiet_hours_use_the_phones_clock_with_approval_as_the_only_exception() {
        // UTC instead of phone time, inclusivity errors or ignoring disabled done change this matrix.
        let settings = enrolled();
        let accepted = |minute: u64| {
            [Kind::Approval, Kind::Waiting, Kind::Error, Kind::Done]
                .map(|kind| settings.accepts(kind, minute * 60))
        };
        assert_eq!(
            [0, 899, 900, 1439].map(accepted),
            [
                [true, true, true, false],
                [true, true, true, false],
                [true, false, false, false],
                [true, false, false, false],
            ]
        );
        let mut other = settings;
        other.utc_offset = -300;
        other.notify.approval = false;
        other.notify.done = true;
        assert_eq!(
            [0u64, 780].map(
                |minute| [Kind::Approval, Kind::Waiting, Kind::Error, Kind::Done]
                    .map(|kind| other.accepts(kind, minute * 60))
            ),
            [[false, true, true, true], [false, true, true, true]]
        );
        assert_eq!(
            [Kind::Approval, Kind::Waiting, Kind::Error, Kind::Done]
                .map(|kind| other.accepts(kind, 779 * 60)),
            [false, false, false, false]
        );
    }
}
