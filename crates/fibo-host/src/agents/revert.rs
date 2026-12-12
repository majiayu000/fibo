//! Strict counterparts to the read-only turn_edits adapters. A shortened
//! record must fail the entire plan instead of looking like a smaller edit.
use fibo_core::model::Agent;
use fibo_core::turn_diff::{restore::checked_patch, Edit, RawHunk};
use serde_json::Value;
use std::io;

fn incomplete() -> io::Error {
    io::Error::other(t!("这一轮的编辑记录不完整，无法安全还原"))
}

fn stale() -> io::Error {
    io::Error::other(t!("会话、目录或文件已变化，请重新打开改动面板"))
}

pub(crate) fn original(agent: Agent, v: &Value) -> Option<String> {
    if agent == Agent::Claude {
        v["toolUseResult"]["originalFile"]
            .as_str()
            .map(str::to_owned)
    } else {
        None
    }
}

pub(crate) fn edits(
    agent: Agent,
    v: &Value,
    first: bool,
    key: &str,
) -> io::Result<Vec<(String, Edit)>> {
    match agent {
        Agent::Codex => codex(v, first, key),
        Agent::Claude => claude(v, first, key),
        _ => Err(incomplete()),
    }
}

fn codex(v: &Value, first: bool, key: &str) -> io::Result<Vec<(String, Edit)>> {
    let event = &v["payload"];
    let kind = event["type"].as_str();
    let opening = v["type"] == "event_msg" && matches!(kind, Some("task_started" | "turn_started"));
    if opening != first || (first && event["turn_id"].as_str().is_some_and(|id| id != key)) {
        return Err(stale());
    }
    let item = &event["item"];
    if v["type"] != "event_msg"
        || kind != Some("item_completed")
        || item["type"] != "FileChange"
        || item["status"] != "completed"
    {
        return Ok(Vec::new());
    }
    let entries = item["changes"].as_object().ok_or_else(incomplete)?;
    let mut edits = Vec::new();
    for (path, change) in entries {
        if !change["move_path"].is_null() {
            return Err(incomplete());
        }
        let edit = match change["type"].as_str() {
            Some("add") => Edit::Created(
                change["content"]
                    .as_str()
                    .ok_or_else(incomplete)?
                    .to_owned(),
            ),
            Some("update") => Edit::Patched(
                change["unified_diff"]
                    .as_str()
                    .and_then(checked_patch)
                    .ok_or_else(incomplete)?,
            ),
            _ => return Err(incomplete()),
        };
        edits.push((path.to_owned(), edit));
    }
    Ok(edits)
}

fn claude(v: &Value, first: bool, key: &str) -> io::Result<Vec<(String, Edit)>> {
    let result = &v["toolUseResult"];
    let content = &v["message"]["content"];
    let prompt = v["type"] == "user"
        && v["isMeta"] != true
        && v["isCompactSummary"] != true
        && result.is_null()
        && (content.is_string()
            || content
                .as_array()
                .is_some_and(|a| a.iter().any(|b| b["type"] == "text")));
    if prompt != first || (first && v["uuid"].as_str().is_some_and(|id| id != key)) {
        return Err(stale());
    }
    if v["type"] != "user" || (result["structuredPatch"].is_null() && result["type"] != "create") {
        return Ok(Vec::new());
    }
    let path = result["filePath"]
        .as_str()
        .ok_or_else(incomplete)?
        .to_owned();
    let edit = if result["type"] == "create" {
        if !result["originalFile"].is_null() {
            return Err(incomplete());
        }
        Edit::Created(
            result["content"]
                .as_str()
                .ok_or_else(incomplete)?
                .to_owned(),
        )
    } else {
        let hunks = result["structuredPatch"]
            .as_array()
            .filter(|h| !h.is_empty())
            .ok_or_else(incomplete)?;
        let hunks: Option<Vec<_>> = hunks.iter().map(claude_hunk).collect();
        Edit::Patched(hunks.ok_or_else(incomplete)?)
    };
    Ok(vec![(path, edit)])
}

fn claude_hunk(h: &Value) -> Option<RawHunk> {
    let lines: Vec<String> = serde_json::from_value(h["lines"].clone()).ok()?;
    let old = lines.iter().filter(|line| !line.starts_with('+')).count();
    let new = lines.iter().filter(|line| !line.starts_with('-')).count();
    if h["oldLines"].as_u64()? != old as u64 || h["newLines"].as_u64()? != new as u64 {
        return None;
    }
    Some(RawHunk {
        old_start: h["oldStart"].as_u64()?.try_into().ok()?,
        new_start: h["newStart"].as_u64()?.try_into().ok()?,
        lines,
    })
}
