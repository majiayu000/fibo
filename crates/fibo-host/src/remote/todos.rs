//! Todos from a phone: note one down, and close or reopen one. Closing is the user's call
//! (`fibo todo` refuses it to Agents); a phone is the user's own hand, so it may.
use super::{
    text,
    writes::{decide_once, edit_once, next_outcome, seen_outcome},
};
use fibo_core::model::*;
use serde_json::Value;
use std::io;
use std::path::Path;

/// `todoadd`: `title`, the `space` id it goes in, and optionally `said`, your words.
pub(super) fn add(socket: &Path, request: &Value, client: Option<&str>) -> io::Result<Value> {
    let title = text(request, "title")?.trim().to_owned();
    if title.is_empty() {
        return Err(io::Error::other(t!("待办要有标题")));
    }
    let edit = Edit::NoteTask {
        space: text(request, "space")?.to_owned(),
        title,
        description: request["said"].as_str().unwrap_or("").trim().to_owned(),
    };
    edit_once(socket, request, client, edit)
}

/// `todooutcome`: the exact outcome and the one shown before this edit.
pub(super) fn outcome(socket: &Path, request: &Value, client: Option<&str>) -> io::Result<Value> {
    let id = text(request, "task")?.to_owned();
    let seen = seen_outcome(request)?;
    let edit = match next_outcome(request)? {
        Some(outcome) => Edit::SetTaskOutcome {
            id,
            outcome,
            seen: Some(seen),
        },
        None => Edit::SnoozeTask { id, seen },
    };
    decide_once(socket, request, client, edit)
}

pub(super) fn workspace(socket: &Path) -> io::Result<Workspace> {
    super::held::workspace(socket)
}
