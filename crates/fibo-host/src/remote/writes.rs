//! Writes that change this machine's workbench for a client elsewhere (multi-machine
//! step 4, phone v2): open a terminal (with an Agent and its first message, or a
//! conversation to pick back up), end one, settle a conversation, interrupt an Agent, make
//! a folder or a space. Each may carry the client's `request` id and then takes effect
//! once, like the window's own edits.
use super::{named, named_id, ok_reply, text, Access};
use crate::control;
use fibo_core::delivery::{attempt_with_timeout, Settled};
use fibo_core::{agent::Agent, model::*, protocol::*, status};
use fibo_platform::shell;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io;
use std::path::Path;
use std::time::Duration;

/// An Agent as cards name it (`claude`, `codex`): any CLI the registry knows.
pub(super) fn agent_named(socket: &Path, name: &str) -> io::Result<Agent> {
    let find = || {
        Agent::all()
            .into_iter()
            .find(|a| control::agent_label(*a) == name)
    };
    // Built-ins cannot be replaced. A declaration can appear, change commands
    // or disappear between lists, including before the first list on this link.
    if let Some(builtin) = find().filter(|a| a.spec().is_some_and(|s| s.file.is_none())) {
        return Ok(builtin);
    }
    super::held::recognition(socket)?;
    find().ok_or_else(|| io::Error::other(t!("不认识的 agent {name}", name)))
}

/// `open`: a shell in a new tab of the space that holds `cwd` (else the first space),
/// started in `cwd` (else the space's directory). Replies `{terminal, tab}`. With `agent`
/// the shell runs it, `prompt` its first message, as the window resumes a conversation;
/// with `resume` it picks that conversation back up, in its own directory; with `task` it
/// starts that todo's Agent in its space, handed the todo.
pub(super) fn open(
    socket: &Path,
    request: &Value,
    client: Option<&str>,
    access: &Access,
) -> io::Result<Value> {
    let worktree = match request.get("worktree") {
        None => false,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| io::Error::other(t!("worktree 必须是真或假")))?,
    };
    let device = access.device.as_ref().map(|(id, _)| id.as_str());
    let legacy_id = named_id(device.or(client), request);
    if worktree
        && (legacy_id.is_none()
            || request["space"].as_str().is_none_or(str::is_empty)
            || request["agent"].as_str().is_none_or(str::is_empty)
            || request["resume"].as_str().is_some_and(|id| !id.is_empty())
            || request["task"].as_str().is_some_and(|id| !id.is_empty()))
    {
        return Err(io::Error::other(t!(
            "请在已选空间里用 Agent 新开会话，再建 worktree"
        )));
    }
    let mut named = legacy_id.as_ref().map(|id| {
        // The relay knows this device's identity independently of its hello fields.
        let scope = if device.is_some() { "device" } else { "stdio" };
        let request_id = RequestId {
            client: format!("open:{scope}:{}", id.client),
            id: id.id.clone(),
        };
        (request_id, open_fingerprint(request))
    });
    let worktree_name = || request["prompt"].as_str().unwrap_or_default().to_owned();
    let w = match &named {
        Some((request, fingerprint)) => {
            let lookup = if worktree {
                Request::RemoteOpenWorktree {
                    request: request.clone(),
                    fingerprint: fingerprint.clone(),
                    launch: None,
                    name: worktree_name(),
                }
            } else {
                Request::RemoteOpen {
                    request: request.clone(),
                    fingerprint: fingerprint.clone(),
                    launch: None,
                }
            };
            match open_rpc(socket, &lookup) {
                Ok(Reply::Workspace(w)) => w,
                Ok(reply) => return opened(reply),
                Err(error)
                    if !worktree
                        && error.to_string().starts_with(
                            "unsupported or invalid request: unknown variant `RemoteOpen`,",
                        ) =>
                {
                    // A newer stdio CLI may contact an older host during an upgrade. Only
                    // fall back on explicit rejection of this read-only request.
                    named = None;
                    super::todos::workspace(socket)?
                }
                Err(error) => return Err(error),
            }
        }
        None => super::todos::workspace(socket)?,
    };
    let explicit = match request["agent"].as_str().filter(|a| !a.is_empty()) {
        None => None,
        Some(name) => Some(agent_named(socket, name)?),
    };
    // A todo to work on: its Agent, in its space, handed its words and progress so far,
    // and the conversation started is counted as working for it.
    let task = match request["task"].as_str().filter(|t| !t.is_empty()) {
        None => None,
        Some(id) => Some(
            (w.tasks.iter().find(|t| t.id == id))
                .ok_or_else(|| io::Error::other(t!("这个待办不在了")))?,
        ),
    };
    let agent = explicit.or(task.map(|t| t.agent));
    let handoff = task.map(|t| w.task_handoff(t, "fibo todo note"));
    let prompt =
        (request["prompt"].as_str().filter(|p| !p.trim().is_empty())).or(handoff.as_deref());
    let resume = request["resume"].as_str().filter(|r| !r.is_empty());
    if prompt.is_some() && agent.is_none() && resume.is_none() {
        return Err(io::Error::other(t!("prompt 要和 agent 一起")));
    }
    // Named after the request, a resend finds what the first one opened.
    let name = legacy_id.map_or_else(
        || uuid::Uuid::new_v4().simple().to_string(),
        |legacy| {
            let previous = format!("{}-{}", legacy.client, legacy.id).replace([':', '/'], "-");
            let previous_terminal = format!("remote-{previous}");
            match &named {
                Some((id, _)) if !w.terminals.iter().any(|t| t.id == previous_terminal) => {
                    format!("v2-{:x}", Sha256::digest(json!(id).to_string()))
                }
                // Existing terminals still go through the host's original argv and
                // directory checks before taking ownership of a new receipt.
                _ => previous,
            }
        },
    );
    let (terminal, tab) = (format!("remote-{name}"), format!("remote-tab-{name}"));
    let session = resume
        .map(|id| {
            (w.agent_sessions.iter().find(|s| s.id == id))
                .ok_or_else(|| io::Error::other(t!("这段对话找不到了")))
        })
        .transpose()?;
    // A todo or a resume can supply an Agent the phone did not name.
    let runtime = session.map(|s| s.runtime).or(agent);
    if let Some(inherited) = runtime.filter(|a| Some(*a) != explicit) {
        agent_named(socket, &control::agent_label(inherited))?;
    }
    // Validate launch arguments before returning an existing terminal or creating a tab.
    // Some CLIs cannot receive a new message while restoring an old conversation.
    let shell = shell::interactive();
    let command = match session {
        Some(s) => Some(w.resume_command(s)),
        None => agent.map(|a| a.command()),
    };
    let command = with_model(request, command, runtime, session.is_some())?;
    let pictures = super::images::wanted(socket, request)?;
    let (argv, agent_start) = match command {
        Some(c) => {
            let label = runtime.map(control::agent_label).unwrap_or_default();
            let (argv, first) =
                fibo_host::agent_launch(&shell, &label, c, prompt, &pictures, session.is_some())?;
            // What the host keeps as evidence of which conversation this terminal runs: the
            // one it resumes, else the one that begins with this first message.
            let started = runtime.map(|agent| match session {
                Some(s) => AgentStart::resuming(agent, &s.cli_session_id),
                None => AgentStart::new(agent, first),
            });
            (argv, started)
        }
        None if !pictures.is_empty() => return Err(io::Error::other(t!("图片要和 agent 一起"))),
        None => (shell::stay(&shell), None),
    };
    // Running already: never a second copy of it. The resend of this very open is not that.
    if let Some(live) = session.and_then(|s| status::live_terminal(&w, s)) {
        if live.id != terminal {
            if prompt.is_some() || !pictures.is_empty() {
                return Err(io::Error::other(t!(
                    "这段对话已打开，本次内容未发送，请到原画面发送"
                )));
            }
            let tab = w.terminal_tab(&live.id).map(|t| t.id.clone());
            return Ok(json!({ "terminal": live.id, "tab": tab, "existing": true }));
        }
    }
    let asked = session
        .map(|s| s.cwd.as_str())
        .or_else(|| request["cwd"].as_str())
        .or_else(|| {
            let space = task.map(|t| t.space.as_str())?;
            (w.spaces.iter().find(|s| s.id == space)).map(|s| s.cwd.as_str())
        })
        .filter(|c| !c.is_empty());
    // Picked on the phone: that space and no other. Without one, a todo's own space; else
    // (an older phone) the space whose folder holds the directory, else the first not put aside.
    let picked = request["space"].as_str().filter(|s| !s.is_empty());
    let picked = picked
        .map(|id| {
            (w.spaces.iter().find(|s| s.id == id))
                .ok_or_else(|| io::Error::other(t!("这个空间已经不在了")))
        })
        .transpose()?;
    let space = picked
        .or_else(|| task.and_then(|t| w.spaces.iter().find(|s| s.id == t.space)))
        .or_else(|| {
            asked.and_then(|cwd| {
                w.shown_spaces()
                    .filter(|s| !s.cwd.is_empty() && Path::new(cwd).starts_with(&s.cwd))
                    .max_by_key(|s| s.cwd.len())
            })
        })
        .or_else(|| w.shown_spaces().find(|s| !w.space_quiet(&s.id)))
        .or_else(|| w.shown_spaces().next())
        .cloned();
    // A computer with no space yet (a fresh install, never opened in the window): the folder
    // becomes its first, rather than nothing opening at all. A resend finds it by its folder.
    let space = match space {
        Some(space) => space,
        None => {
            let folder = asked
                .filter(|c| Path::new(c).is_dir())
                .map(str::to_owned)
                .or_else(fibo_platform::dirs::home_str)
                .ok_or_else(|| io::Error::other(t!("那台电脑还没有空间")))?;
            // Another open can have picked the same first folder from an empty snapshot.
            // Let the host match or create it while holding the workspace lock.
            match rpc(
                socket,
                &Request::AddFolderSpace {
                    path: folder,
                    request: None,
                },
            )? {
                Reply::Space(space) => space,
                other => return Err(io::Error::other(format!("unexpected reply: {other:?}"))),
            }
        }
    };
    let space = &space;
    // A conversation's log belongs to its directory: resumed anywhere else, the CLI would
    // not find it.
    if session.is_some() && !asked.is_some_and(|c| Path::new(c).is_dir()) {
        return Err(io::Error::other(t!("这段对话的目录已经不在了")));
    }
    // A space made just now for this open is not in `w` yet; its folder is all it has.
    let start = || match space.cwd.as_str() {
        "" => w.space_start(&space.id, fibo_platform::dirs::home_str().as_deref()),
        own => own.to_owned(),
    };
    let cwd = asked.map_or_else(start, str::to_owned);
    let cwd = if worktree {
        // The host checks the requested location against the current space before changing
        // Git. A missing directory must not turn into a worktree in the fallback folder.
        cwd
    } else {
        Some(cwd)
            .filter(|c| Path::new(c).is_dir())
            .or_else(fibo_platform::dirs::home_str)
            .ok_or_else(|| io::Error::other(t!("目录不存在")))?
    };
    let colors = fibo_core::scheme::LaunchColors::for_socket(socket, &space.id);
    let launch = Request::Launch {
        id: terminal.clone(),
        space: space.id.clone(),
        argv,
        cwd,
        cols: 100,
        rows: 30,
        scheme: colors.base(),
        colors: Some(colors),
        start: agent_start,
    };
    let launch = Request::LaunchTab {
        launch: Box::new(launch),
        task_to_start: task.map(|task| task.id.clone()),
        tab: Tab {
            id: tab,
            space: space.id.clone(),
            default_task: (task.map(|t| t.id.clone()))
                .or_else(|| session.and_then(|s| s.task.clone())),
            title: String::new(),
            layout: Some(fibo_core::layout::Layout::Leaf(terminal.clone())),
        },
    };
    let reply = match named {
        Some((request, fingerprint)) => {
            let launch = Box::new(launch);
            let open = if worktree {
                Request::RemoteOpenWorktree {
                    request,
                    fingerprint,
                    launch: Some(launch),
                    name: worktree_name(),
                }
            } else {
                Request::RemoteOpen {
                    request,
                    fingerprint,
                    launch: Some(launch),
                }
            };
            return opened(open_rpc(socket, &open)?);
        }
        None => rpc(socket, &launch)?,
    };
    let Reply::Workspace(workspace) = reply else {
        return Err(io::Error::other(format!("unexpected reply: {reply:?}")));
    };
    let placed = workspace
        .terminal_tab(&terminal)
        .ok_or_else(|| io::Error::other(t!("画面不存在")))?;
    Ok(json!({ "terminal": terminal, "tab": placed.id, "space": placed.space }))
}

/// `command` with the `model` and `effort` the phone picked for a new conversation.
fn with_model(
    request: &Value,
    command: Option<String>,
    agent: Option<Agent>,
    resuming: bool,
) -> io::Result<Option<String>> {
    let arg = |key: &str| request[key].as_str().filter(|s| !s.is_empty());
    let (model, effort) = (arg("model"), arg("effort"));
    if model.is_none() && effort.is_none() {
        return Ok(command);
    }
    let (Some(command), Some(agent), false) = (command, agent, resuming) else {
        return Err(io::Error::other(t!("只有用 Agent 开新会话时能选模型")));
    };
    let flags = fibo_host::agent_model_flags(&control::agent_label(agent), model, effort)?;
    Ok(Some(command + &flags))
}

fn open_rpc(socket: &Path, request: &Request) -> io::Result<Reply> {
    if !matches!(request, Request::RemoteOpenWorktree { .. }) {
        return rpc(socket, request);
    }
    // Return a pending receipt while Git keeps running in the host. The phone
    // can check again under the same device/request id without timing out its link.
    match attempt_with_timeout(socket, request, Duration::from_secs(2)) {
        Settled::Unknown { .. } => Ok(Reply::RemoteOpenPending),
        Settled::Refused(error)
            if error.starts_with(
                "unsupported or invalid request: unknown variant `RemoteOpenWorktree`,",
            ) =>
        {
            Err(io::Error::other(t!(
                "电脑的 Fibo 后台太旧，更新后才能开新 worktree"
            )))
        }
        result => result.into_result(),
    }
}

fn open_fingerprint(request: &Value) -> String {
    let arg = |key: &str| request[key].as_str().filter(|s| !s.is_empty());
    let prompt = request["prompt"].as_str().filter(|s| !s.trim().is_empty());
    let images = request.get("images").cloned().unwrap_or_else(|| json!([]));
    // Hash only the explicit inputs. The to-do's instructions, current working directory,
    // and stored images may have changed by the time a phone resends the request.
    let mut input = json!([
        arg("agent"),
        arg("task"),
        prompt,
        arg("resume"),
        request["cwd"].as_str(),
        arg("space"),
        images,
    ]);
    // The ordinary open fingerprint is unchanged, including previously saved receipts.
    if request["worktree"] == true {
        input
            .as_array_mut()
            .expect("literal array")
            .push(json!(true));
    }
    // Likewise: only an open that names one says so.
    if arg("model").is_some() || arg("effort").is_some() {
        input
            .as_array_mut()
            .expect("literal array")
            .push(json!({ "model": arg("model"), "effort": arg("effort") }));
    }
    format!("{:x}", Sha256::digest(input.to_string()))
}

fn opened(reply: Reply) -> io::Result<Value> {
    match reply {
        Reply::RemoteOpened {
            terminal,
            tab,
            space,
        } => Ok(json!({ "terminal": terminal, "tab": tab, "space": space })),
        Reply::RemoteOpenPending => Ok(json!({ "pending": true })),
        Reply::RemoteOpenInterrupted => Ok(json!({ "interrupted": true })),
        Reply::RemoteOpenRetained { reason } => {
            Ok(json!({ "interrupted": true, "reason": reason }))
        }
        other => Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
}

/// `addspace`: the host remembers which space it made or matched for this request.
pub(super) fn add_space(socket: &Path, request: &Value, client: Option<&str>) -> io::Result<Value> {
    let path = super::dirs::expand(text(request, "path")?)?;
    let make = Request::AddFolderSpace {
        path: path.to_string_lossy().into_owned(),
        request: named_id(client, request),
    };
    match rpc(socket, &make)? {
        Reply::Space(space) => Ok(json!(space)),
        other => Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
}

/// 先不管 a space, or take it back: the same switch as the window's. Its conversations come
/// back to the phone on the next `list`.
pub(super) fn space_quiet(
    socket: &Path,
    request: &Value,
    client: Option<&str>,
) -> io::Result<Value> {
    let id = super::text(request, "space")?.to_owned();
    let quiet = (request["quiet"].as_bool())
        .ok_or_else(|| io::Error::other(t!("quiet 要是 true 或 false")))?;
    edit_once(socket, request, client, Edit::SetSpaceQuiet { id, quiet })?;
    Ok(json!({}))
}

/// `stop`: interrupts the Agent's turn, as the window's 中断这一轮 does. The host checks it is
/// working inside the named act, so a resend gets the first reply even though it has stopped
/// since. A key sent is not a turn stopped: this replies once the host says so.
pub(super) fn stop(socket: &Path, request: &Value, client: Option<&str>) -> io::Result<Value> {
    let id = text(request, "terminal")?.to_owned();
    let target = super::turn_input::target(request, true)?;
    let run = request["run"]
        .as_str()
        .filter(|run| !run.is_empty())
        .ok_or_else(|| io::Error::other(t!("无法确认原来的 Agent 和轮次，请刷新后再操作")))?
        .to_owned();
    let interrupt = Request::ControlAgent {
        id: id.clone(),
        target: target.clone(),
        action: AgentControl::Interrupt { run: run.clone() },
    };
    ok_reply(rpc(socket, &named(client, request, interrupt))?)?;
    let await_interrupt = Request::ControlAgent {
        id,
        target,
        action: AgentControl::AwaitInterrupt { run },
    };
    match rpc(socket, &await_interrupt)? {
        Reply::Interrupted { closed_background } => {
            Ok(json!({ "closed_background": closed_background }))
        }
        other => Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
}

/// `mkdir`: one new folder in an existing one. A folder already there is what was asked
/// for, so a resend after a lost reply succeeds too.
pub(super) fn mkdir(request: &Value) -> io::Result<Value> {
    let path = fibo_host::folders::make_dir(text(request, "path")?)?;
    Ok(json!({ "path": path.to_string_lossy() }))
}

/// `end`: closes a terminal's pane and stops it.
pub(super) fn end(socket: &Path, request: &Value, client: Option<&str>) -> io::Result<Value> {
    let edit = Edit::ClosePane {
        terminal: text(request, "terminal")?.to_owned(),
    };
    edit_once(socket, request, client, edit)
}

/// The phone must echo what it read. Old clients leave `seen` out and cannot settle.
pub(super) fn seen_outcome(request: &Value) -> io::Result<Outcome> {
    serde_json::from_value(request["seen"].clone())
        .map_err(|_| io::Error::other(t!("手机和电脑的 Fibo 协议不一致，请把两端更新到同一版本")))
}

/// The field name is intentionally new so an older proxy cannot apply a versioned edit.
const DEFER_ONE_HOUR: &str = "DeferOneHour";

/// None means the explicit one-hour instruction. Only the host can choose
/// its deadline after ruling out a replay.
pub(super) fn next_outcome(request: &Value) -> io::Result<Option<Outcome>> {
    let value = request.get("next_outcome").ok_or_else(|| {
        io::Error::other(t!("手机和电脑的 Fibo 协议不一致，请把两端更新到同一版本"))
    })?;
    if value.as_str() == Some(DEFER_ONE_HOUR) {
        return Ok(None);
    }
    Ok(Some(serde_json::from_value(value.clone())?))
}

/// Settlement and undo both use the outcome and turn the phone acted on.
pub(super) fn outcome(socket: &Path, request: &Value, client: Option<&str>) -> io::Result<Value> {
    let id = text(request, "session")?.to_owned();
    let seen = SeenSession {
        outcome: seen_outcome(request)?,
        turn: text(request, "turn")?.to_owned(),
    };
    let edit = match next_outcome(request)? {
        Some(outcome) => Edit::SetOutcome {
            id,
            outcome,
            seen: Some(seen),
        },
        None => Edit::SnoozeSession { id, seen },
    };
    decide_once(socket, request, client, edit)
}

/// `continueafter`: ticks or unticks 额度恢复后接着做 for the turn the phone's card showed.
/// Core decides whether it may (`Workspace::continue_after_quota`), as for the window.
pub(super) fn continue_after(
    socket: &Path,
    request: &Value,
    client: Option<&str>,
) -> io::Result<Value> {
    let ControlTarget { session, turn } = super::turn_input::target(request, true)?;
    let on =
        (request["on"].as_bool()).ok_or_else(|| io::Error::other(t!("on 要是 true 或 false")))?;
    let edit = Edit::ContinueAfterQuota { session, turn, on };
    edit_once(socket, request, client, edit)
}

pub(super) fn decide_once(
    socket: &Path,
    request: &Value,
    client: Option<&str>,
    edit: Edit,
) -> io::Result<Value> {
    let version = request["version"].as_str().ok_or_else(|| {
        io::Error::other(t!("手机和电脑的 Fibo 协议不一致，请把两端更新到同一版本"))
    })?;
    let write = Request::DecideOutcome {
        edit,
        version: version.to_owned(),
        request: named_id(client, request),
    };
    match rpc(socket, &write)? {
        Reply::OutcomeApplied { version, current }
            if request["next_outcome"].as_str() == Some(DEFER_ONE_HOUR) =>
        {
            Ok(json!({ "version": version, "current": current }))
        }
        Reply::OutcomeApplied { version, .. } => Ok(json!({ "version": version })),
        other => Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
}

pub(super) fn edit_once(
    socket: &Path,
    request: &Value,
    client: Option<&str>,
    edit: Edit,
) -> io::Result<Value> {
    let request = named_id(client, request);
    match rpc(socket, &Request::Edit { request, edit })? {
        Reply::Workspace(_) => Ok(json!({})),
        other => Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
}
