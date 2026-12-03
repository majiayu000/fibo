//! The ops a machine may list in `hello`. `image` keeps a picture for a later `send`;
//! `steer` says `send` takes `how` (`queue` or `steer`, see the host's `turn_input`); `effort`
//! says `modes` and `setmode` take the kind `effort`; `spacequiet` puts a space aside or takes it
//! back, and `list` names the ones put aside in `quiet`. `sendnow` sends what the Agent has
//! queued without waiting for the step at hand; `toolslast` says `toolcalls` takes `last`;
//! `agentcontrol` says stop, sendnow and mode requests carry the displayed session and turn.
//! `approvalscope` says `answer` checks the displayed session and turn.
//! `openimages` says `open` takes `images`, pictures for the new Agent's first message.
//! `file` reads a Markdown or plain-text file in a terminal's folder, for a chat's file link.
//! `transcribe` turns a phone's recording into text on the computer; listed only where it can.

/// Every op, in the order `hello` lists them.
pub const OPS: &[&str] = &[
    "hello",
    "list",
    "cards",
    "read",
    "send",
    "keys",
    "input",
    "answer",
    "approvalscope",
    "ask",
    "trust",
    "update",
    "chat",
    "events",
    "watch",
    "resize",
    "open",
    "end",
    "outcome",
    "close",
    "ping",
    "relaylearned",
    "diff",
    "dirs",
    "mkdir",
    "stop",
    "quota",
    "lastsession",
    "addspace",
    "usage",
    "toolcalls",
    "toolcall",
    "backfill",
    "todoadd",
    "todooutcome",
    "suggestion",
    "modes",
    "setmode",
    "image",
    "steer",
    "effort",
    "spacequiet",
    "sendnow",
    "agentcontrol",
    "toolslast",
    "openimages",
    "file",
    "transcribe",
];
