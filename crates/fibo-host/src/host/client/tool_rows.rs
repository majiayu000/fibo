//! A conversation's rows for a phone. `Chat`, `ToolCalls`, `ToolCall` and `Backfill` all
//! read on a connection of their own once the host lock is released, so a log's many records
//! never wait on the host's lock nor hold up the terminals behind it.
use super::*;

/// The calling thread gives way to everything else. On a thread of its own, so nothing else
/// that runs on a client's thread is slowed by it afterwards.
fn give_way() {
    fibo_platform::process::give_way();
}

/// A conversation's raw log, and a connection to read its rows on once the lock is let go.
fn tool_log(
    shared: &Shared,
    session: &str,
) -> io::Result<(ToolLog, String, crate::log_index::Index)> {
    let host = lock(shared)?;
    let s = (host.workspace.agent_sessions.iter())
        .find(|s| s.id == session)
        .ok_or_else(|| io::Error::other(t!("会话不存在")))?;
    let log = ToolLog {
        path: s.transcript.clone(),
        runtime: s.runtime,
    };
    let id = s.cli_session_id.clone();
    let index = host.index.forker()?;
    drop(host);
    Ok((log, id, index.open()?))
}

pub(super) fn dispatch(shared: &Shared, request: Request) -> io::Result<Reply> {
    match request {
        Request::Chat {
            session,
            after,
            before,
            limit,
            tools,
        } => {
            let (runtime, cli_id, transcript, partial_history, from_offset, index) = {
                let host = lock(shared)?;
                let s = host
                    .workspace
                    .agent_sessions
                    .iter()
                    .find(|s| s.id == session)
                    .ok_or_else(|| io::Error::other(t!("会话不存在")))?;
                let (partial_history, from_offset) = host
                    .workspace
                    .content
                    .get(&session)
                    .map_or((false, 0), |c| (c.partial_history, c.from_offset));
                (
                    s.runtime,
                    s.cli_session_id.clone(),
                    s.transcript.clone(),
                    partial_history,
                    from_offset,
                    host.index.forker()?,
                )
            };
            let page = index
                .open()?
                .read_for(runtime, &cli_id, &transcript, |index| {
                    let floor = if partial_history {
                        index.read_from(&transcript, from_offset)?
                    } else {
                        0
                    };
                    let (messages, more) =
                        index.chat(&transcript, floor, after, before, limit, tools)?;
                    let stops = match tools {
                        true => {
                            index.chat_stops(&transcript, floor, after, before, more, &messages)?
                        }
                        false => Vec::new(),
                    };
                    let partial = floor > 0 || (partial_history && from_offset == 0);
                    Ok(Reply::Chat {
                        messages,
                        generation: index.chat_generation(&transcript)?,
                        more,
                        partial,
                        stops,
                    })
                })?;
            Ok(page.unwrap_or_else(|| Reply::Chat {
                messages: Vec::new(),
                generation: String::new(),
                more: false,
                partial: false,
                stops: Vec::new(),
            }))
        }
        Request::ToolCalls {
            session,
            seq,
            after,
            limit,
            last,
            stopped,
        } => {
            let (log, id, index) = tool_log(shared, &session)?;
            let (tools, rows, next) = index
                .read_for(log.runtime, &id, &log.path, |index| {
                    let seq = match seq {
                        None if stopped => index.stopped_at(&log.path)?,
                        seq => seq,
                    };
                    match last {
                        Some(n) => index.last_tool_calls(&log.path, seq, n),
                        None => index.tool_calls(&log.path, seq, after, limit),
                    }
                })?
                .unwrap_or_default();
            Ok(Reply::ToolCalls {
                log,
                tools,
                rows,
                next,
            })
        }
        Request::ToolCall { session, call } => {
            let (log, id, index) = tool_log(shared, &session)?;
            let row = index
                .read_for(log.runtime, &id, &log.path, |index| {
                    index.tool_call(&log.path, &call)
                })?
                .flatten()
                .ok_or_else(|| io::Error::other(t!("这条工具调用不在记录里")))?;
            Ok(Reply::ToolCall { log, row })
        }
        Request::ReadTestOutput {
            session,
            turn,
            source,
        } => read_test_output(shared, &session, &turn, &source),
        Request::Backfill { session } => {
            let (log, id, index) = tool_log(shared, &session)?;
            let path = log.path.clone();
            let runtime = log.runtime;
            let read = std::thread::spawn(move || {
                give_way();
                index.backfill(log.runtime, &id, &log.path)
            })
            .join()
            .map_err(|_| io::Error::other(t!("读更早的消息时出错")))??;
            if read.added > 0 {
                let host = lock(shared)?;
                let unbound = host
                    .workspace
                    .agent_sessions
                    .iter()
                    .any(|s| s.id == session && !s.current);
                if unbound
                    && host.unbound_pids.values().any(|(terminal, agent)| {
                        *agent == runtime && host.workspace.current_agent(terminal).is_none()
                    })
                {
                    if let Some(events) = &host.log_events {
                        events.file(path.into());
                    }
                }
            }
            Ok(Reply::Backfilled {
                added: read.added,
                done: read.done,
            })
        }
        other => Err(io::Error::other(format!("not a tool request: {other:?}"))),
    }
}

fn read_test_output(
    shared: &Shared,
    session: &str,
    turn: &str,
    source: &fibo_core::content::Source,
) -> io::Result<Reply> {
    use crate::{tool_result_line, tool_text};

    let gone = || io::Error::other(t!("找不到这次测试的原始输出"));
    let (runtime, cli_id, index) = {
        let host = lock(shared)?;
        let s = host
            .workspace
            .agent_sessions
            .iter()
            .find(|s| s.id == session)
            .ok_or_else(gone)?;
        let card = host.workspace.content.get(session).ok_or_else(gone)?;
        if s.transcript != source.path
            || card.turn_key != turn
            || !card.failed_tests().any(|record| record.source == *source)
        {
            return Err(gone());
        }
        (s.runtime, s.cli_session_id.clone(), host.index.forker()?)
    };
    let ids = index
        .open()?
        .read_for(runtime, &cli_id, &source.path, |index| {
            index.result_ids_at(&source.path, source.inode, source.offset)
        })?
        .ok_or_else(gone)?;
    let line = tool_text::ToolLogReader::open(&source.path)
        .and_then(|mut log| log.line(source.inode, source.offset))
        .ok_or_else(gone)?;
    // One raw result can be indexed for both a command and its later read.
    // When a record carries different result texts, its offset alone is ambiguous.
    if ids.len() == 3 {
        return Err(gone());
    }
    let mut outputs = ids
        .iter()
        .filter_map(|id| tool_result_line(runtime, &line, id));
    let output = outputs.next().ok_or_else(gone)?;
    if outputs.any(|other| other.text != output.text) {
        return Err(gone());
    }
    let cleaned = tool_text::clean(&output.text);
    let preview = tool_text::ends(&cleaned, 96 << 10, 0);
    Ok(Reply::TestOutput {
        truncated: preview.total > preview.head.len() as u64,
        text: preview.head,
    })
}
