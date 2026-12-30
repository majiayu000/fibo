//! `PassOn`: reads what a conversation stopped at its usage limit was doing, and starts
//! another Agent on it when the user said so. The old conversation is left as it is, except
//! that it no longer goes on by itself: two would then do the same work.
use super::*;
use fibo_core::model::Agent;
use fibo_core::pass_on::{Before, PassOn};
use fibo_core::protocol::ChatMessage;
use sha2::{Digest, Sha256};

/// Messages read back, tool counts with them.
pub(in crate::host) const BACK: usize = 400;

pub(super) fn dispatch(shared: &Shared, ask: PassOn) -> io::Result<Reply> {
    match ask {
        PassOn::Read { session, turn } => {
            offered(&lock(shared)?.workspace, &session, &turn, None)?;
            read(shared, &session).map(Reply::Text)
        }
        PassOn::Start {
            session,
            turn,
            agent,
            text,
            terminal,
        } => start(
            shared,
            (&session, &turn),
            agent,
            &text,
            terminal,
            super::dispatch,
        ),
        PassOn::StartNamed {
            request,
            session,
            turn,
            agent,
            text,
        } => named(
            shared,
            request,
            (&session, &turn),
            agent,
            &text,
            super::dispatch,
        ),
    }
}

/// One at a time, so a resend that crosses the first finds its receipt. Never taken under Host.
static NAMED: Mutex<()> = Mutex::new(());

/// A phone's start. Its receipt is kept as a phone's `open` keeps one, so a resend gets the
/// terminal the first opened, also once the old conversation moved on.
fn named(
    shared: &Shared,
    request: RequestId,
    on: (&str, &str),
    agent: Agent,
    text: &str,
    launch: impl FnOnce(&Shared, Request) -> io::Result<Reply>,
) -> io::Result<Reply> {
    let digest = |v: serde_json::Value| format!("{:x}", Sha256::digest(v.to_string()));
    let fingerprint = digest(serde_json::json!(["passon", on, agent, text]));
    let _one = NAMED.lock().unwrap_or_else(|e| e.into_inner());
    let asked = Request::RemoteOpen {
        request: request.clone(),
        fingerprint: fingerprint.clone(),
        launch: None,
    };
    let opened = super::dispatch(shared, asked)?;
    if matches!(opened, Reply::RemoteOpened { .. }) {
        return Ok(opened);
    }
    offered(&lock(shared)?.workspace, on.0, on.1, Some(agent))?;
    if read(shared, on.0)? != text {
        return Err(io::Error::other(t!(
            "交接内容和你看到的不一样了，没有交接，请重新看一遍"
        )));
    }
    let terminal = format!("remote-passon-{}", digest(serde_json::json!(request)));
    start(shared, on, agent, text, terminal, |shared, tab| {
        let open = Request::RemoteOpen {
            request,
            fingerprint,
            launch: Some(Box::new(tab)),
        };
        launch(shared, open)
    })
}

/// The turn is the one the user saw, still at its limit, and `agent` is one it goes to.
fn offered(w: &Workspace, session: &str, turn: &str, agent: Option<Agent>) -> io::Result<()> {
    let to = w.pass_on_to(session);
    let fits = agent.map_or(!to.is_empty(), |a| to.contains(&a));
    if fits && w.current_turn(session) == Some(turn) {
        return Ok(());
    }
    Err(io::Error::other(t!(
        "这个会话已经不是停在额度上的那一轮了，没有交接"
    )))
}

fn read(shared: &Shared, session: &str) -> io::Result<String> {
    let (s, todo) = {
        let host = lock(shared)?;
        let w = &host.workspace;
        let s = (w.agent_sessions.iter().find(|s| s.id == session))
            .ok_or_else(|| io::Error::other(t!("会话不存在")))?;
        let todo = (s.task.as_ref())
            .and_then(|id| w.tasks.iter().find(|t| &t.id == id))
            .map(|t| w.task_handoff(t, "fibo todo note"));
        ((**s).clone(), todo)
    };
    // Its text alone was never enough to go on from: without the log there is no handing over.
    if !std::fs::metadata(&s.transcript).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return Err(io::Error::other(t!(
            "读不到原来的完整记录，交接内容不够接着做"
        )));
    }
    let (messages, more) = chat(shared, session, None, BACK)?;
    let first = if more {
        let from_the_top = chat(shared, session, Some(0), 20)?.0;
        from_the_top.into_iter().find(|m| m.user)
    } else {
        None
    };
    Ok(Before {
        agent: s.runtime,
        log: &s.transcript,
        todo,
        first,
        messages,
    }
    .text())
}

pub(in crate::host) fn chat(
    shared: &Shared,
    session: &str,
    after: Option<i64>,
    limit: usize,
) -> io::Result<(Vec<ChatMessage>, bool)> {
    let ask = Request::Chat {
        session: session.to_owned(),
        after,
        before: None,
        limit,
        tools: after.is_none(),
    };
    match tool_rows::dispatch(shared, ask)? {
        Reply::Chat { messages, more, .. } => Ok((messages, more)),
        _ => Ok((vec![], false)),
    }
}

fn start(
    shared: &Shared,
    (session, turn): (&str, &str),
    agent: Agent,
    text: &str,
    terminal: String,
    launch: impl FnOnce(&Shared, Request) -> io::Result<Reply>,
) -> io::Result<Reply> {
    let (request, unticked) = {
        let mut host = lock(shared)?;
        // Asked again after a lost reply: it is there already.
        if host.workspace.terminals.iter().any(|t| t.id == terminal) {
            return Ok(Reply::Workspace(host.snapshot()));
        }
        offered(&host.workspace, session, turn, Some(agent))?;
        let request = request(&host.workspace, session, agent, text, terminal)?;
        let ticked = host.workspace.scheduled_for(session).cloned();
        if ticked.as_ref().is_some_and(|e| !e.waiting()) {
            // Sent, being sent or dropped: nothing left to take back but one being typed.
            if matches!(
                ticked.map(|e| e.step),
                Some(fibo_core::model::Step::Acting { .. })
            ) {
                return Err(io::Error::other(t!(
                    "正在向原来的对话发「继续」，先看它有没有接着做"
                )));
            }
            (request, None)
        } else {
            if ticked.is_some() {
                set_ticked(&mut host, session, None)?;
            }
            (request, ticked)
        }
    };
    launch(shared, request).inspect_err(|_| {
        // Nothing took over: what was ticked goes on waiting.
        if let (Some(entry), Ok(mut host)) = (unticked, lock(shared)) {
            if let Err(e) = set_ticked(&mut host, session, Some(entry)) {
                log::warn!("could not tick {session} again: {e}");
            }
        }
    })
}

fn set_ticked(
    host: &mut Host,
    session: &str,
    entry: Option<fibo_core::model::Scheduled>,
) -> io::Result<()> {
    let mut next = host.workspace.clone();
    let all = next.scheduled.get_or_insert_default();
    match entry {
        Some(entry) => all.insert(session.to_owned(), entry),
        None => all.remove(session),
    };
    host.commit(next)
}

fn request(
    w: &Workspace,
    session: &str,
    agent: Agent,
    text: &str,
    terminal: String,
) -> io::Result<Request> {
    let s = (w.agent_sessions.iter().find(|s| s.id == session))
        .ok_or_else(|| io::Error::other(t!("会话不存在")))?;
    if !std::path::Path::new(&s.cwd).is_dir() {
        return Err(io::Error::other(t!("原来的目录不在了，没有交接")));
    }
    let space = (w.session_space(s).map(str::to_owned))
        .or_else(|| w.shown_spaces().next().map(|s| s.id.clone()))
        .ok_or_else(|| io::Error::other(t!("还没有空间")))?;
    AgentTab {
        agent,
        text,
        space,
        cwd: s.cwd.clone(),
        task: s.task.clone(),
        only_one: false,
        terminal,
    }
    .request()
}

#[cfg(test)]
#[path = "pass_on_tests.rs"]
mod tests;
