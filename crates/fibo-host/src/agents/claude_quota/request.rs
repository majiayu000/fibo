//! Date a status line by the main-thread request whose reply it describes.
//! Claude Code can refresh its prompt cache minutes after that request.
use crate::agents::{claude::Claude, Adapter};
use serde::Deserialize;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

// At reply completion 90/90 matched samples had the pair in the last 32 KiB.
// Never walk back through a long conversation to find a missing request.
const TAIL: u64 = 64 * 1024;

#[derive(Deserialize, PartialEq, Default)]
struct Counts {
    input_tokens: u64,
    output_tokens: u64,
    cache_creation_input_tokens: u64,
    cache_read_input_tokens: u64,
}

#[derive(Deserialize)]
struct Message {
    usage: Counts,
}

// Skip all message bodies, tool inputs and request parameters.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    session_id: &'a str,
    id: Option<&'a str>,
    timestamp: Option<&'a str>,
    query_source: Option<&'a str>,
    request_ref: Option<&'a str>,
    is_sidechain: Option<bool>,
    message: Option<Message>,
}

pub(super) fn millis(doc: &Value, now: u64) -> Option<u64> {
    let session = doc["session_id"].as_str()?;
    let counts = Counts::deserialize(&doc["context_window"]["current_usage"]).ok()?;
    if counts == Counts::default() {
        return None;
    }
    let path = Path::new(doc["transcript_path"].as_str()?)
        .canonicalize()
        .ok()?;
    let root = Claude
        .root(&fibo_platform::dirs::home()?)
        .canonicalize()
        .ok()?;
    if !path.starts_with(root)
        || !path.is_file()
        || path.file_name()?.to_str()? != format!("{session}.jsonl")
    {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let offset = file.metadata().ok()?.len().saturating_sub(TAIL);
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = Vec::with_capacity(TAIL as usize);
    file.take(TAIL).read_to_end(&mut buf).ok()?;
    let mut lines = buf.split(|b| *b == b'\n');
    if offset != 0 {
        lines.next(); // The first line may be partial.
    }
    let ms = lookup(lines.rev(), session, &counts)?;
    (ms / 1000 <= now).then_some(ms)
}

fn lookup<'a>(
    lines: impl Iterator<Item = &'a [u8]>,
    session: &str,
    counts: &Counts,
) -> Option<u64> {
    let mut reference = None;
    let mut at = None;
    for line in lines {
        if memchr::memmem::find(line, b"\"requestRef\"").is_none()
            && memchr::memmem::find(line, b"\"api-request\"").is_none()
        {
            continue;
        }
        let Ok(row) = serde_json::from_slice::<Row>(line) else {
            continue;
        };
        if row.session_id != session || row.is_sidechain == Some(true) {
            continue;
        }
        match row.kind {
            "assistant" if row.message.is_some_and(|m| &m.usage == counts) => {
                // Several blocks can describe one reply. Two different requests
                // with the same counts are ambiguous, even in this short tail.
                let id = row.request_ref?;
                if reference.is_some_and(|r| r != id) {
                    return None;
                }
                reference = Some(id);
            }
            "api-request"
                if reference.is_some()
                    && row.id == reference
                    && row.query_source == Some("repl_main_thread") =>
            {
                let stamp = row.timestamp?.parse::<jiff::Timestamp>().ok()?;
                at = u64::try_from(stamp.as_millisecond()).ok();
            }
            _ => {}
        }
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_one_main_thread_request_can_explain_the_counts() {
        let usage = json!({"input_tokens":1,"output_tokens":2,
            "cache_creation_input_tokens":3,"cache_read_input_tokens":4});
        let counts = Counts::deserialize(&usage).unwrap();
        let request = json!({"type":"api-request","id":"a","sessionId":"s",
            "querySource":"repl_main_thread","timestamp":"2026-12-26T08:22:33.635Z"});
        let reply = json!({"type":"assistant","sessionId":"s","requestRef":"a",
            "message":{"usage":usage}});
        let read = |rows: &[Value]| {
            let lines: Vec<_> = rows.iter().map(Value::to_string).collect();
            lookup(lines.iter().rev().map(|s| s.as_bytes()), "s", &counts)
        };
        let mut other = reply.clone();
        other["requestRef"] = "b".into();
        assert_eq!(read(&[request.clone(), reply.clone(), other.clone()]), None);
        other["isSidechain"] = true.into();
        assert_eq!(
            read(&[request.clone(), reply.clone(), reply.clone(), other]),
            Some(1_798_273_353_635)
        );
        let mut wrong_session = request.clone();
        wrong_session["sessionId"] = "another".into();
        assert_eq!(read(&[wrong_session, reply.clone()]), None);
        let mut replay = reply;
        replay["type"] = "api-request-blob".into();
        assert_eq!(read(&[request, replay]), None);
    }
}
