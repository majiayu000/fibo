//! What a paired device may do. The machine enforces it; a client reads it from `hello`
//! to show only what will work.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Sees terminals, screens and events.
    View,
    /// Also answers approvals.
    Answer,
    /// Also types and presses keys.
    Full,
}

impl Role {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "view" => Some(Self::View),
            "answer" => Some(Self::Answer),
            "full" => Some(Self::Full),
            _ => None,
        }
    }
    /// As people read it.
    pub fn label(self) -> &'static str {
        match self {
            Self::View => bi!("只看", "View only"),
            Self::Answer => bi!("能答审批", "Can approve"),
            Self::Full => bi!("完全控制", "Full control"),
        }
    }
    pub fn allows(self, op: &str) -> bool {
        match op {
            // `dirs` shows the machine's folders, so it is no read for a lesser role.
            "send" | "keys" | "input" | "resize" | "open" | "end" | "outcome" | "dirs"
            | "mkdir" | "stop" | "lastsession" | "addspace" | "spacequiet" | "trust" | "update"
            | "hooks" | "modes" | "setmode" | "todoadd" | "todooutcome" | "image" | "sendnow"
            | "agents" => self == Self::Full,
            // The machine types 继续 later because of it: what sending a message needs.
            "continueafter" => self == Self::Full,
            // Only of use to start it, and starting types nothing less than `open` does.
            "passon" | "passonstart" => self == Self::Full,
            // Words `chat` would give this role, found rather than paged to.
            "search" => true,
            // A file's whole text, though only in a conversation's folder: as `diff`'s patches.
            "file" => self == Self::Full,
            // Words `hello` lists to say what an op also takes: each goes with its op.
            "turndiff" | "filemedia" | "steer" | "effort" | "agentcontrol" | "openimages"
            | "openworktree" | "openmodel" | "senddraft" | "transcribe" => self == Self::Full,
            "toolslast" => true,
            "answer" | "approvalscope" | "pushanswer" => self != Self::View,
            "push" | "pushopen" | "pushdisable" | "pushreminder" => true,
            "hello" | "ping" | "list" | "cards" | "read" | "chat" | "watch" | "events"
            | "close" | "diff" | "quota" | "usage" | "toolcalls" | "toolcall" | "backfill"
            | "suggestion" | "ask" | "relaylearned" => true,
            _ => false,
        }
    }
}

/// Ops that change something on the machine; the machine logs each one.
pub fn acts(op: &str) -> bool {
    matches!(
        op,
        "send"
            | "keys"
            | "input"
            | "answer"
            | "pushanswer"
            | "open"
            | "end"
            | "outcome"
            | "mkdir"
            | "stop"
            | "addspace"
            | "spacequiet"
            | "trust"
            | "update"
            | "hooks"
            | "setmode"
            | "todoadd"
            | "todooutcome"
            | "image"
            | "sendnow"
            | "continueafter"
            | "passonstart"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_op_reaches_a_full_phone() {
        for op in crate::ops::OPS {
            assert!(
                Role::Full.allows(op),
                "{op} is listed in hello but no role allows it"
            );
        }
    }

    #[test]
    fn roles_allow_only_what_they_name() {
        for op in [
            "hello",
            "list",
            "cards",
            "read",
            "chat",
            "watch",
            "events",
            "close",
            "diff",
            "quota",
            "usage",
            "toolcalls",
            "toolcall",
            "toolslast",
            "backfill",
            "suggestion",
            "ask",
            "search",
        ] {
            assert!(Role::View.allows(op));
        }
        for op in [
            "dirs",
            "mkdir",
            "stop",
            "open",
            "lastsession",
            "addspace",
            "spacequiet",
            "trust",
            "update",
            "hooks",
            "todoadd",
            "todooutcome",
            "image",
            "sendnow",
            "steer",
            "senddraft",
            "effort",
            "openimages",
            "openworktree",
            "openmodel",
            "file",
            "turndiff",
            "filemedia",
            "transcribe",
            "agents",
            "continueafter",
            "passon",
            "passonstart",
        ] {
            assert!(!Role::Answer.allows(op) && Role::Full.allows(op), "{op}");
        }
        assert!(!Role::View.allows("answer") && !Role::View.allows("send"));
        assert!(Role::Answer.allows("answer") && !Role::Answer.allows("keys"));
        assert!(Role::Answer.allows("approvalscope") && !Role::View.allows("approvalscope"));
        assert!(Role::Full.allows("send") && Role::Full.allows("keys"));
        for role in [Role::View, Role::Answer, Role::Full] {
            assert!(!role.allows("future_operation"));
            assert!(!role.allows(""));
            assert!(role.allows("ping"));
        }
        assert_eq!(Role::parse("admin"), None);
        assert_eq!(serde_json::to_string(&Role::Answer).unwrap(), r#""answer""#);
        assert!(acts("keys") && acts("mkdir") && acts("addspace") && !acts("watch"));
        assert!(acts("todoadd") && acts("todooutcome") && acts("image") && acts("sendnow"));
        assert!(acts("continueafter") && !acts("agents"));
        assert!(acts("passonstart") && !acts("passon") && !acts("search"));
        assert!(!acts("diff") && !acts("dirs") && !acts("quota") && !acts("usage"));
        assert!(!acts("toolcalls") && !acts("toolcall") && !acts("suggestion") && !acts("file"));
    }
}
