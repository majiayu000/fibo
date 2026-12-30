//! `fibo handoff`: the receipt of an Agent taking over as 总管, and what Fibo itself holds 总管
//! to, whichever CLI plays it: one that has not taken over changes nothing, and an answer for
//! the user goes past the user first (docs/decisions/2026-12-30-manager-handover.md).
use super::todo::own_terminal;
use super::*;
use fibo_core::handover::DeskAsk;

pub(super) const USAGE: &str = tk!("\
fibo handoff accept <编号> [--tasks <待办,待办>]
                                           接手当总管时交回执：交接单上的编号，和你核对过的每一件待办。
                                             和 Fibo 记的对上了，你就在位，原来的总管退下；对不上会说少了哪几件");

pub(super) fn handoff(a: Args) -> io::Result<()> {
    match a.arg(0, t!("子命令（accept）"))? {
        "accept" => {}
        other => {
            return Err(io::Error::other(t!(
                "没有 fibo handoff {other}\n用法：\n{usage}",
                other,
                usage = a.usage()
            )))
        }
    }
    let w = workspace(&a.socket)?;
    let tasks = a.value("tasks").unwrap_or_default();
    say(
        &a,
        DeskAsk::Accept {
            id: a.arg(1, t!("编号"))?.into(),
            tasks: (tasks.split([',', '，', ' ']))
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect(),
            by: own_terminal(&w),
        },
    )
}

fn say(a: &Args, ask: DeskAsk) -> io::Result<()> {
    match rpc(&a.socket, &Request::ManagerDesk(ask))? {
        Reply::Text(text) => {
            println!("{text}");
            Ok(())
        }
        other => Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
}

/// Commands that hand out work or write down how it stands.
fn acts(name: &str, first: Option<&str>) -> bool {
    match name {
        "send" | "prompt" | "key" | "split" | "run" | "close" => true,
        "todo" | "step" => first.is_some_and(|sub| sub != "list"),
        _ => false,
    }
}

/// One that takes over reads until its receipt is good: the old one is 总管 until then.
pub(super) fn may_act(name: &str, a: &Args) -> io::Result<()> {
    if fibo_host::terminal_env().is_none() || !acts(name, a.positional.first().map(String::as_str))
    {
        return Ok(());
    }
    // A host that does not answer is the command's own to report.
    match workspace(&a.socket) {
        Ok(w) => not_yet(&w, own_terminal(&w).as_deref()),
        Err(_) => Ok(()),
    }
}
fn not_yet(w: &Workspace, me: Option<&str>) -> io::Result<()> {
    let Some(h) = w.handover().filter(|h| Some(h.to.as_str()) == me) else {
        return Ok(());
    };
    Err(io::Error::other(t!(
        "你还没接手，现在只能看。核对完先交回执：fibo handoff accept {id} --tasks <你核对过的每一件>",
        id = h.id
    )))
}

/// The caller's terminal when it is 总管 on a host that asks the user for it.
pub(super) fn manager(w: &Workspace) -> Option<String> {
    w.manager_desk.as_ref()?;
    own_terminal(w).filter(|me| w.is_manager_terminal(me))
}

/// `prompt --force` from 总管: the user sees the question and the answer before it is typed.
pub(super) fn ask_user(
    a: &Args,
    by: String,
    session: &AgentSession,
    text: String,
) -> io::Result<()> {
    let terminal = session.terminal.clone().unwrap_or_default();
    say(
        a,
        DeskAsk::AskAnswer {
            by,
            terminal,
            session: session.id.clone(),
            text,
        },
    )
}

/// `send` and `key` from 总管 into a question would answer it past the user.
pub(super) fn past_the_user(w: &Workspace, id: &str) -> io::Result<()> {
    if phase(w, id) != Phase::Waiting || manager(w).is_none() {
        return Ok(());
    }
    Err(io::Error::other(t!(
        "它在等人回答，没有发送。知道用户怎么定的，就用 fibo prompt {id} --force \"…\"，Fibo 给用户看过、准了才发",
        id
    )))
}

#[cfg(test)]
#[path = "handoff_tests.rs"]
mod tests;
