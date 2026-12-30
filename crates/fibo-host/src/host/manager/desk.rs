//! `Request::ManagerDesk`: one 总管 takes over from another, and 总管's answers for the user
//! wait for the user. The position and what belongs to it move at one moment, once the new
//! one's receipt fits what Fibo keeps; until then the old one is 总管
//! (docs/decisions/2026-12-30-manager-handover.md).
use super::*;
use fibo_core::content::now;
use fibo_core::handover::{in_hand, users_words, DeskAsk, Sheet, Why, SAID};
use fibo_core::model::{AnswerAsk, Handover, ManagerDesk, HANDOVER_PATIENCE};

/// Conversations read back for the user's words; one before them is only in its log.
const TALKS: usize = 5;

pub(in crate::host) fn dispatch(shared: &Shared, ask: DeskAsk) -> io::Result<Reply> {
    match ask {
        DeskAsk::Read { id, from, agent } => read(shared, &id, from.as_deref(), agent),
        DeskAsk::Start {
            id,
            from,
            agent,
            text,
            terminal,
        } => match from {
            Some(from) => take(
                shared,
                Taking {
                    id,
                    from,
                    agent,
                    text: &text,
                    terminal,
                },
                client::launch::dispatch,
            ),
            // Nobody to wait for: it is 总管 at once.
            None => {
                let first = First {
                    agent: Some(agent),
                    told: Some(&text),
                };
                start_with(shared, first, terminal, None, client::launch::dispatch)
            }
        },
        DeskAsk::Accept { id, tasks, by } => accept(shared, &id, &tasks, by.as_deref()),
        DeskAsk::Wait { id } => change(shared, &id, |h| h.until = now() + HANDOVER_PATIENCE),
        DeskAsk::Force { id } => force(shared, &id),
        DeskAsk::Cancel { id } => cancel(shared, &id),
        DeskAsk::AskAnswer {
            by,
            terminal,
            session,
            text,
        } => {
            let asked = (terminal.as_str(), session.as_str());
            ask_answer(shared, &by, asked, text, |host, id, text| {
                let option = wait::pick::option(host, id, text)?;
                if option.is_none() {
                    client::takes_a_message(host, id)?;
                }
                Ok(option)
            })
        }
        DeskAsk::Answer { ask, send } => answer(shared, &ask, send, |shared, ask| {
            let AnswerAsk { terminal, text, .. } = ask;
            match &ask.option {
                Some(key) => {
                    wait::pick::press_option(shared, terminal, key, text).map_err(client::not_typed)
                }
                None => client::send_text(shared, terminal, text, true, Some(&ask.session)),
            }
        }),
    }
}

fn refuse<T>(why: impl Into<String>) -> io::Result<T> {
    Err(io::Error::other(why.into()))
}

/// The one the user looked at is still the one there is.
fn same(w: &Workspace, from: Option<&str>) -> io::Result<()> {
    let now = match w.manager() {
        Manager::Up { terminal, .. } => Some(terminal.id.as_str()),
        _ => None,
    };
    match now == from {
        true => Ok(()),
        false => refuse(t!("总管的对话已变化，请重新确认要结束的对话")),
    }
}

fn read(shared: &Shared, id: &str, from: Option<&str>, agent: Agent) -> io::Result<Reply> {
    let w = lock(shared)?.snapshot();
    settled(&w)?;
    same(&w, from)?;
    // Said before the user reads a sheet it could not be given.
    if !crate::agents::launch::takes(&agent.key().to_lowercase()).message {
        return refuse(t!(
            "{agent} 启动时收不了交接单，接不了手，换别家吧",
            agent = agent.name()
        ));
    }
    let manager = w.manager();
    let (old, last) = match manager {
        Manager::Up { session, .. } => (manager.agent(), session),
        Manager::Down { last, .. } => (manager.agent(), last),
        Manager::Never => (None, None),
    };
    let Some(old) = old else {
        return refuse(t!("总管还没有对话可以接着，先开始一个"));
    };
    let limit = last
        .and_then(|s| w.content.get(&s.id))
        .is_some_and(|c| fibo_core::quota_limit::renews_at(c).is_some());
    let mut sheet = Sheet {
        id,
        from: old,
        to: agent,
        holds: from.is_some(),
        why: match () {
            _ if limit => Why::Limit,
            _ if old == agent => Why::Fresh,
            _ => Why::Asked,
        },
        said: vec![],
        more: false,
        last: None,
        unread: false,
        log: (last.map(|s| s.transcript.as_str()))
            .filter(|log| std::fs::metadata(log).is_ok_and(|m| m.is_file() && m.len() > 0)),
    };
    // Every 总管 before it heard some of what the user wants, not only the last.
    let folder = w.manager_folder().unwrap_or_default();
    let passed =
        |id: &String| (w.manager_desk.as_ref()).is_some_and(|desk| desk.passed_over.contains(id));
    let mut talks: Vec<_> = (w.agent_sessions.iter())
        .filter(|s| s.cwd == folder && !s.transcript.is_empty() && !passed(&s.id))
        .collect();
    talks.sort_by_key(|s| std::cmp::Reverse(w.session_updated(s)));
    sheet.more = talks.len() > TALKS;
    for talk in talks.into_iter().take(TALKS) {
        let (messages, more) =
            match client::launch::chat(shared, &talk.id, None, client::launch::BACK) {
                Ok(read) => read,
                Err(e) => {
                    log::warn!("{}: not read for the handover: {e}", talk.id);
                    sheet.unread = true;
                    continue;
                }
            };
        if last.is_some_and(|s| s.id == talk.id) {
            sheet.last = (messages.iter().rev())
                .find(|m| !m.user && !m.text.trim().is_empty())
                .map(|m| m.text.clone());
        }
        let mut said: Vec<_> = (messages.iter())
            .filter(|m| users_words(m))
            .map(|m| m.text.clone())
            .collect();
        sheet.more |= more;
        said.append(&mut sheet.said);
        sheet.said = said;
        if sheet.said.len() >= SAID {
            let extra = sheet.said.len() - SAID;
            sheet.said.drain(..extra);
            sheet.more = true;
            break;
        }
    }
    Ok(Reply::Text(sheet.text(&w, now())))
}

struct Taking<'a> {
    id: String,
    from: String,
    agent: Agent,
    text: &'a str,
    terminal: String,
}

/// Starts the new one beside the old one, which stays 总管.
fn take(
    shared: &Shared,
    taking: Taking<'_>,
    dispatch: impl FnOnce(&Shared, Request) -> io::Result<Reply>,
) -> io::Result<Reply> {
    let _one = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    let root = {
        let host = lock(shared)?;
        let w = &host.workspace;
        // Asked again after a lost reply: it is there already.
        if w.terminals.iter().any(|t| t.id == taking.terminal) {
            return Ok(Reply::Workspace(host.snapshot()));
        }
        settled(w)?;
        same(w, Some(&taking.from))?;
        host.store.folder()?
    };
    let folder = crate::manager::write_folder(&root)?;
    let request = {
        let mut host = lock(shared)?;
        let folder = settle_folder(&mut host, &folder)?;
        let first = First {
            agent: Some(taking.agent),
            told: Some(taking.text),
        };
        let request = launch(&host.workspace, first, taking.terminal.clone(), folder)?;
        // Before its tab: the newest one would be 总管 for a moment.
        let at = now();
        desk(&mut host, |desk| {
            desk.handover = Some(Handover {
                id: taking.id,
                from: taking.from,
                to: taking.terminal,
                agent: taking.agent,
                at,
                until: at + HANDOVER_PATIENCE,
                left_out: vec![],
                tries: 0,
            })
        })?;
        request
    };
    if let Err(e) = dispatch(shared, request) {
        desk(&mut *lock(shared)?, |desk| desk.handover = None)?;
        return Err(e);
    }
    Ok(Reply::Workspace(lock(shared)?.snapshot()))
}

/// Every change of the desk. Answers whose question is gone go with it.
fn desk(host: &mut Host, change: impl FnOnce(&mut ManagerDesk)) -> io::Result<()> {
    let standing: Vec<_> = (host.snapshot().manager_answers())
        .map(|ask| ask.id.clone())
        .collect();
    let mut next = host.workspace.clone();
    let desk = next.manager_desk.get_or_insert_default();
    desk.answers.retain(|ask| standing.contains(&ask.id));
    change(desk);
    host.commit(next)
}

/// The handover the user or a receipt means, if it is still under way.
fn under_way(w: &Workspace, id: &str) -> io::Result<Handover> {
    match w.handover().filter(|h| h.id == id) {
        Some(h) => Ok(h.clone()),
        None => refuse(t!("这次换人已经结束了")),
    }
}

fn change(shared: &Shared, id: &str, change: impl FnOnce(&mut Handover)) -> io::Result<Reply> {
    let mut host = lock(shared)?;
    under_way(&host.workspace, id)?;
    desk(&mut host, |desk| {
        desk.handover.as_mut().map(change);
    })?;
    Ok(Reply::Workspace(host.snapshot()))
}

fn accept(shared: &Shared, id: &str, tasks: &[String], by: Option<&str>) -> io::Result<Reply> {
    let _one = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    let handover = {
        let mut host = lock(shared)?;
        let w = host.snapshot();
        let in_office =
            matches!(w.manager(), Manager::Up { terminal, .. } if Some(terminal.id.as_str()) == by);
        let Some(handover) = w.handover().cloned() else {
            return match in_office {
                true => Ok(Reply::Text(t!("你已经在位了，接着做就行。").into())),
                false => refuse(t!(
                    "没有等你接手的事：用户选了不换，或者已经换过了。停下来，不要派活。"
                )),
            };
        };
        if by != Some(handover.to.as_str()) {
            return refuse(t!("只有正在接手的那个能交回执"));
        }
        if handover.id != id {
            return refuse(t!("编号不对，交接单第一行写着这次的编号"));
        }
        let checked = named(&w, tasks)?;
        let left: Vec<_> = (in_hand(&w, now()).iter())
            .map(|h| h.task)
            .filter(|task| !checked.contains(&task.id.as_str()))
            .cloned()
            .collect();
        if !left.is_empty() {
            let again = handover.tries == 0;
            desk(&mut host, |desk| {
                if let Some(h) = &mut desk.handover {
                    h.tries += 1;
                    h.left_out = left.iter().map(|t| t.id.clone()).collect();
                }
            })?;
            let left: Vec<_> = (left.iter())
                .map(|t| format!("{}（{}）", t.title, fibo_core::model::short_id(&w, &t.id)))
                .collect();
            let left = left.join(t!("、"));
            return match again {
                true => refuse(t!(
                    "回执少了：{left}。再核对一次，然后重新交一份写全的回执。",
                    left
                )),
                false => refuse(t!(
                    "回执还是少了：{left}。停下来，等用户决定换不换；先告诉用户你核对到了什么。",
                    left
                )),
            };
        }
        handover
    };
    let waiting = hand_office_over(shared, &handover)?;
    let mut said = t!("你在位了。原来的总管退下了，派出去的会话以后向你汇报。").to_owned();
    if waiting > 0 {
        said.push_str(&t!(
            "换的时候攒下了 {n} 份汇报，你这一轮说完就送来。",
            n = waiting
        ));
    }
    Ok(Reply::Text(said))
}

/// The todos a receipt names, by the start of their ids.
fn named<'a>(w: &'a Workspace, given: &[String]) -> io::Result<Vec<&'a str>> {
    let mut found = vec![];
    for id in given.iter().map(|id| id.trim()).filter(|id| !id.is_empty()) {
        let mut fits = w.tasks.iter().filter(|t| t.id.starts_with(id));
        match (fits.next(), fits.next()) {
            (Some(task), None) => found.push(task.id.as_str()),
            (None, _) => return refuse(t!("没有这个待办：{needle}", needle = id)),
            _ => return refuse(t!("不止一个待办的编号以 {id} 开头，多写几位", id)),
        }
    }
    Ok(found)
}

/// The one moment 总管 changes: position, reports and answers go together, then the old one's
/// terminal ends. How many reports wait for the new one.
fn hand_office_over(shared: &Shared, handover: &Handover) -> io::Result<usize> {
    {
        let mut host = lock(shared)?;
        let old = (host.workspace.current_agent(&handover.from)).map(|s| s.id.clone());
        let mut next = host.workspace.clone();
        next.manager_desk.get_or_insert_default().handover = None;
        // It would go on by itself at the end of its limit, and be a second one.
        if let (Some(old), Some(all)) = (&old, &mut next.scheduled) {
            all.remove(old);
        }
        host.commit(next)?;
    }
    if let Err(e) = close(shared, &handover.from) {
        // Not 总管 any more all the same: nothing is sent to it.
        log::warn!("the old manager's terminal {} stays: {e}", handover.from);
    }
    Ok(lock(shared)?.report_back.for_manager())
}

fn close(shared: &Shared, terminal: &str) -> io::Result<()> {
    let edit = {
        let host = lock(shared)?;
        let w = &host.workspace;
        let Some(tab) = w.terminal_tab(terminal) else {
            return Ok(());
        };
        Edit::CloseTab {
            id: tab.id.clone(),
            expect: Some(w.tab_terminals(&tab.id)),
        }
    };
    client::edit::edit(shared, edit, None).map(drop)
}

fn force(shared: &Shared, id: &str) -> io::Result<Reply> {
    let _one = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    let handover = {
        let mut host = lock(shared)?;
        let w = host.snapshot();
        let handover = under_way(&w, id)?;
        let runs =
            (w.terminals.iter()).any(|t| t.id == handover.to && t.state == ProcessState::Running);
        if !runs || w.current_agent(&handover.to).is_none() {
            return refuse(t!("它还没有开始对话，换过去就没有总管了"));
        }
        let left: Vec<_> = (handover.left_out.iter())
            .filter_map(|id| w.tasks.iter().find(|t| t.id == *id))
            .map(|t| t.title.as_str())
            .collect();
        let mut text =
            t!("用户让你直接接手：你在位了，原来的总管退下了。先看清楚再动手。").to_owned();
        if !left.is_empty() {
            text.push_str(&t!(
                "你的回执里没有这几件，先核对：{left}。",
                left = left.join(t!("、"))
            ));
        }
        host.report_back.tell_manager(from_fibo("handover", &text));
        handover
    };
    hand_office_over(shared, &handover)?;
    Ok(Reply::Workspace(lock(shared)?.snapshot()))
}

/// The new one's terminal first: with the handover gone, the newest tab is 总管.
fn cancel(shared: &Shared, id: &str) -> io::Result<Reply> {
    let _one = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    let (handover, session) = {
        let host = lock(shared)?;
        let w = &host.workspace;
        let Some(handover) = w.handover().filter(|h| h.id == id).cloned() else {
            return Ok(Reply::Workspace(host.snapshot()));
        };
        let session = (w.agent_sessions.iter())
            .filter(|s| s.terminal.as_ref() == Some(&handover.to))
            .max_by_key(|s| s.current)
            .map(|s| s.id.clone());
        (handover, session)
    };
    close(shared, &handover.to)?;
    let mut host = lock(shared)?;
    desk(&mut host, |desk| {
        desk.handover = None;
        desk.pass_over(session);
    })?;
    Ok(Reply::Workspace(host.snapshot()))
}

fn from_fibo(event: &str, text: &str) -> String {
    format!("<fibo event=\"{event}\">\n{text}\n</fibo>")
}

fn ask_answer(
    shared: &Shared,
    by: &str,
    (terminal, session): (&str, &str),
    text: String,
    fits: impl FnOnce(&Host, &str, &str) -> io::Result<Option<(String, String)>>,
) -> io::Result<Reply> {
    let mut host = lock(shared)?;
    let w = host.snapshot();
    same(&w, Some(by))?;
    let content = (w.current_agent(terminal))
        .filter(|s| s.id == session)
        .and_then(|_| w.content.get(session))
        .filter(|c| c.waits_for_answer());
    let Some(content) = content else {
        return refuse(t!("它已经不在等回答了，没有问用户；看一眼画面再说"));
    };
    let (option, text) = match fits(&host, terminal, &text)? {
        Some((key, label)) => (Some(key), label),
        None => (None, text),
    };
    let event = content.event_key(fibo_core::hook::Event::Waiting);
    let ask = AnswerAsk {
        id: uuid::Uuid::new_v4().to_string(),
        terminal: terminal.into(),
        session: session.into(),
        question: content.waiting.trim().into(),
        event,
        text,
        option,
        at: now(),
    };
    desk(&mut host, |desk| {
        // Thought better of it: the user is asked once about one question.
        (desk.answers).retain(|a| (&a.session, &a.event) != (&ask.session, &ask.event));
        desk.answers.push(ask);
    })?;
    Ok(Reply::Text(
        t!("还没发：Fibo 已经把它的问题和你要回的话给用户看了，用户准了就自动发过去，结果会送到你这里。不用等，也不用再问用户一遍。")
            .into(),
    ))
}

/// Taken off the desk before it is typed: a second click finds nothing to send twice.
fn answer(
    shared: &Shared,
    id: &str,
    send: bool,
    typed: impl FnOnce(&Shared, &AnswerAsk) -> io::Result<()>,
) -> io::Result<Reply> {
    let (ask, who) = {
        let mut host = lock(shared)?;
        let w = host.snapshot();
        let Some(ask) = w.manager_answers().find(|a| a.id == id).cloned() else {
            return refuse(t!("这个问题已经有回答了，或者它不再问了，没有发送"));
        };
        let who = (w.current_agent(&ask.terminal)).map_or(String::new(), |s| w.session_title(s));
        desk(&mut host, |desk| desk.answers.retain(|a| a.id != id))?;
        (ask, who)
    };
    if send {
        if let Err(e) = typed(shared, &ask) {
            if client::not_typed_error(&e) {
                let mut host = lock(shared)?;
                desk(&mut host, |desk| desk.answers.push(ask))?;
            }
            return Err(e);
        }
    }
    let AnswerAsk { terminal, text, .. } = &ask;
    let said = match send {
        true => t!(
            "用户准了，已经把「{text}」发给「{who}」（{terminal}）。",
            text,
            who,
            terminal
        ),
        false => t!(
            "用户不准把「{text}」发给「{who}」（{terminal}），没有发。先问用户想怎么答。",
            text,
            who,
            terminal
        ),
    };
    let mut host = lock(shared)?;
    host.report_back.tell_manager(from_fibo("answer", &said));
    // Looks at the queue: nothing else may change for a while.
    host.bump_overlay_revision()?;
    Ok(Reply::Workspace(host.snapshot()))
}

#[cfg(test)]
#[path = "desk_tests.rs"]
mod tests;
