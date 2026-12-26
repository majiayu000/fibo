//! `fibo split` and `close`: opening a pane beside a terminal or in its side tab, and closing one.
use super::*;
use fibo_core::agent::Agent;
use fibo_core::delivery::{attempt, Settled};

/// Side tabs are named after the terminal they serve: `side~<terminal>`, then `~2`, `~3`.
const SIDE: &str = fibo_core::model::SIDE_TAB;

/// Where a new pane goes: beside a pane, or into a side tab that does not exist yet.
#[derive(PartialEq, Eq)]
enum Placement {
    Beside {
        target: String,
        axis: Axis,
        share: u16,
        cols: u16,
        rows: u16,
    },
    NewTab {
        id: String,
        title: String,
    },
}
fn split_room(socket: &Path, target: &str, axis: Axis, share: u16) -> io::Result<(u16, u16)> {
    match rpc(
        socket,
        &Request::SplitRoom {
            target: target.to_owned(),
            axis,
            share,
        },
    )? {
        Reply::Size { cols, rows } => Ok((cols, rows)),
        other => Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
}
/// Room for a split, including enough cells for an Agent in the new pane.
fn room(
    socket: &Path,
    target: &str,
    axis: Axis,
    share: u16,
    agent: bool,
) -> io::Result<(u16, u16)> {
    let (cols, rows) = split_room(socket, target, axis, share)?;
    if agent {
        Layout::agent_pane_fits(cols, rows).map_err(io::Error::other)?;
    }
    Ok((cols, rows))
}
/// The terminal a tab's side tabs belong to: its top-left pane, where the user started.
/// A side pane split again fills the same side tabs rather than starting a chain.
fn side_owner(w: &Workspace, tab: &Tab, terminal: &str) -> String {
    if let Some(owner) = tab.id.strip_prefix(SIDE).and_then(|r| r.split('~').next()) {
        return owner.to_owned();
    }
    w.tab_terminals(&tab.id)
        .into_iter()
        .next()
        .unwrap_or_else(|| terminal.to_owned())
}
/// The first side tab of `owner` with room for one more pane, beside its last pane,
/// right if that fits and down otherwise; or the next side tab to open.
fn side_placement(
    socket: &Path,
    w: &Workspace,
    owner: &str,
    command: &[String],
) -> io::Result<Placement> {
    // Named for what it runs, not for who asked: `fibo run codex` from Claude opens
    // 「Codex 的旁屏」; a plain shell opens 「终端的旁屏」.
    let agent = Agent::named_in_command(command);
    let name = agent
        .map(|g| g.name().to_owned())
        .unwrap_or_else(|| t!("终端").into());
    // 「Claude 的旁屏」, 「终端的旁屏」.
    let ascii = name.ends_with(|c: char| c.is_ascii());
    for n in 1.. {
        let id = if n == 1 {
            format!("{SIDE}{owner}")
        } else {
            format!("{SIDE}{owner}~{n}")
        };
        let Some(tab) = w.tabs.iter().find(|tab| tab.id == id) else {
            let title = match (ascii, n) {
                (true, 1) => t!("{name} 的旁屏", name),
                (true, _) => t!("{name} 的旁屏 {n}", name, n),
                (false, 1) => t!("{name}的旁屏", name),
                (false, _) => t!("{name}的旁屏 {n}", name, n),
            };
            return Ok(Placement::NewTab { id, title });
        };
        let panes = w.tab_terminals(&tab.id);
        if Layout::automatic_split_capacity(panes.len()).is_err() {
            continue;
        }
        let Some(last) = panes.last() else {
            continue;
        };
        for axis in [Axis::Right, Axis::Down] {
            if let Ok((cols, rows)) = room(socket, last, axis, 5000, agent.is_some()) {
                return Ok(Placement::Beside {
                    target: last.clone(),
                    axis,
                    share: 5000,
                    cols,
                    rows,
                });
            }
        }
    }
    unreachable!("there is always a next side tab")
}
/// A pane opened beside a terminal, or in its side tab.
pub(super) struct Opened {
    pub(super) id: String,
    pub(super) tab: Option<String>,
    pub(super) tab_title: String,
    pub(super) beside: Option<String>,
    /// Why it went to a side tab instead of beside, when it did.
    pub(super) overflow: Option<String>,
    pub(super) worktree: Option<String>,
}
pub(super) fn split(a: Args) -> io::Result<()> {
    let opened = open(&a, a.arg(0, t!("终端"))?, &a.rest, a.has("tab"), None)?;
    if a.has("json") {
        println!(
            "{}",
            serde_json::json!({
                "id": opened.id,
                "tab": opened.tab,
                "tab_title": opened.tab_title,
                "beside": opened.beside,
                "overflow": opened.overflow,
            })
        );
    } else {
        println!("{}", opened.id);
        if let Some(why) = &opened.overflow {
            // On stderr, so `id=$(fibo split …)` still captures only the id.
            eprintln!(
                "{}",
                t!(
                    "{why}，开在了「{tab}」标签（不切换用户的画面）",
                    why,
                    tab = opened.tab_title
                )
            );
        }
    }
    Ok(())
}
/// Opens a shell beside `needle`'s terminal (or in its side tab when `to_tab`, when that
/// tab is full, or when a split would leave a half too small) running `command`.
pub(super) fn open(
    a: &Args,
    needle: &str,
    command: &[String],
    to_tab: bool,
    worktree_name: Option<&str>,
) -> io::Result<Opened> {
    if a.has("here") && to_tab {
        return Err(io::Error::other(t!("--here 和 --tab 只能选一个")));
    }
    let w = workspace(&a.socket)?;
    let target = resolve(&w, needle)?;
    let source = w
        .terminals
        .iter()
        .find(|term| term.id == target)
        .ok_or_else(|| io::Error::other(t!("终端不存在")))?;
    // A pane there would be in no list: 总管's space is out of sight but for its conversation.
    if source.space == MANAGER_SPACE {
        return Err(io::Error::other(t!(
            "总管旁边不开分屏：用 fibo run <agent> <任务> --space <空间> 开到要做事的空间里"
        )));
    }
    let share = match a.value("size") {
        None => 5000,
        Some(v) => {
            let f: f64 = v
                .parse()
                .map_err(|_| io::Error::other(t!("--size 需要 0 到 1 之间的小数")))?;
            if !(f > 0.0 && f < 1.0) {
                return Err(io::Error::other(t!("--size 需要 0 到 1 之间的小数")));
            }
            ((f * 10000.0).round() as u16).clamp(1, 9999)
        }
    };
    let axis = if a.has("down") {
        Axis::Down
    } else {
        Axis::Right
    };
    let choose = |workspace: &Workspace| {
        let tab = workspace
            .terminal_tab(&target)
            .filter(|tab| tab.space == source.space)
            .ok_or_else(|| io::Error::other(t!("这个终端没有摆在任何画面里，不能在它旁边分屏")))?;
        let why = if to_tab {
            t!("按 --tab").to_owned()
        } else if let Err(why) =
            Layout::automatic_split_capacity(workspace.tab_terminals(&tab.id).len())
        {
            if a.has("here") {
                return Err(io::Error::other(t!(
                    "{why}，不再往里加；去掉 --here 会开在旁屏标签",
                    why,
                )));
            }
            why
        } else {
            match room(
                &a.socket,
                &target,
                axis,
                share,
                Agent::named_in_command(command).is_some(),
            ) {
                Ok((cols, rows)) => {
                    let placement = Placement::Beside {
                        target: target.clone(),
                        axis,
                        share,
                        cols,
                        rows,
                    };
                    return Ok((placement, None));
                }
                Err(e) if a.has("here") => return Err(e),
                Err(e) => e.to_string(),
            }
        };
        let owner = side_owner(workspace, tab, &target);
        Ok((
            side_placement(&a.socket, workspace, &owner, command)?,
            Some(why),
        ))
    };
    // Ask before starting anything, so a refused --here split leaves nothing behind.
    let (mut placement, mut overflow) = choose(&w)?;
    let mut cwd = match a.value("cwd") {
        Some(dir) => fibo_platform::fs::canonical(Path::new(dir))
            .map_err(|e| io::Error::other(t!("--cwd {dir}：{e}", dir, e)))?
            .to_string_lossy()
            .into_owned(),
        // Where that shell is now, as the workbench's own split does.
        None => match rpc(&a.socket, &Request::TerminalCwd { id: target.clone() }) {
            Ok(Reply::Cwd(dir)) if Path::new(&dir).is_dir() => dir,
            _ => source.cwd.clone(),
        },
    };
    let worktree = if let Some(name) = worktree_name {
        let request = Request::NewWorktree {
            base: None,
            from: cwd,
            name: name.to_owned(),
        };
        cwd = match rpc(&a.socket, &request)? {
            Reply::Text(path) => path,
            other => return Err(io::Error::other(format!("unexpected reply: {other:?}"))),
        };
        Some(cwd.clone())
    } else {
        None
    };
    let argv = split_argv(&fibo_platform::shell::interactive(), command);
    let id = format!(
        "split-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    );
    // A new tab's pane is sized by the workbench once that tab is shown.
    let (cols, rows) = match &placement {
        Placement::Beside { cols, rows, .. } => (*cols, *rows),
        Placement::NewTab { .. } => (100, 30),
    };
    let colors = fibo_core::scheme::LaunchColors::for_socket(&a.socket, &source.space);
    let launch = attempt(
        &a.socket,
        &Request::Launch {
            id: id.clone(),
            space: source.space.clone(),
            argv,
            cwd,
            cols,
            rows,
            scheme: colors.base(),
            colors: Some(colors),
            start: fibo_host::codex_split_start(command),
        },
    );
    if let Settled::Unknown { sent: true, error } = launch {
        return Err(io::Error::new(
            error.kind(),
            t!(
                "无法确认终端 {id} 是否已启动，请先用 fibo list 核对\n{error}",
                id,
                error
            ),
        ));
    }
    match launch.into_result()? {
        Reply::Workspace(_) => (),
        other => return Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
    let started = Instant::now();
    let result = loop {
        let (edit, beside) = match &placement {
            Placement::Beside {
                target,
                axis,
                share,
                ..
            } => (
                Edit::SplitPane {
                    target: target.clone(),
                    terminal: id.clone(),
                    axis: *axis,
                    before: false,
                    share: *share,
                    forced: false,
                },
                Some(target.clone()),
            ),
            Placement::NewTab { id: tab, title } => (
                Edit::CreateTab {
                    tab: Tab {
                        id: tab.clone(),
                        space: source.space.clone(),
                        default_task: None,
                        title: title.clone(),
                        layout: Some(Layout::Leaf(id.clone())),
                    },
                },
                None,
            ),
        };
        let place = Request::Edit {
            request: Some(RequestId::fresh()),
            edit,
        };
        let (error, refused) = match deliver(
            &a.socket,
            &place,
            PATIENCE.saturating_sub(started.elapsed()),
        ) {
            Settled::Confirmed(Reply::Workspace(after)) => break Ok((after, beside)),
            Settled::Unknown { sent: false, error } => break Err(error),
            Settled::Refused(reason) => (io::Error::other(reason), true),
            Settled::Unknown { sent: true, error } => (error, false),
            Settled::Confirmed(other) => (
                io::Error::other(format!("unexpected reply: {other:?}")),
                false,
            ),
        };
        // A new host can refuse a replay after the previous host placed the
        // terminal. An unconfirmed request can also commit after this read.
        let keep = |detail: String| {
            io::Error::new(
                error.kind(),
                t!(
                    "终端 {id} 已启动，未继续摆放或停止。请先用 fibo list 核对\n{detail}",
                    id,
                    detail
                ),
            )
        };
        let after = workspace(&a.socket)
            .map_err(|e| keep(t!("{error}\n读取终端布局失败（{e}）", error, e)))?;
        if after.terminal_tab(&id).is_some() {
            if refused {
                return Err(keep(error.to_string()));
            }
            break Ok((after, beside));
        }
        if !refused {
            return Err(keep(error.to_string()));
        }
        // Another CLI can take the intended spot. Replan only once we know
        // our own PTY still has no tab and this request was refused.
        if started.elapsed() >= PATIENCE {
            break Err(error);
        }
        let (next, why) = match choose(&after) {
            Ok(next) => next,
            Err(e) => break Err(e),
        };
        if next == placement {
            break Err(error);
        }
        placement = next;
        overflow = why;
    };
    let (after, beside) = result.map_err(|error| {
        match rpc(&a.socket, &Request::Stop { id: id.clone() }).and_then(expect_ok) {
            Ok(()) => error,
            Err(e) => io::Error::new(error.kind(), t!(
                "终端 {id} 已启动，请先用 fibo list 核对\n放入标签失败（{error}）\n无法确认已停止（{e}）", id, error, e
            )),
        }
    })?;
    let placed = after.terminal_tab(&id);
    Ok(Opened {
        tab: placed.map(|tab| tab.id.clone()),
        tab_title: after.terminal_tab_title(&id),
        id,
        beside,
        overflow,
        worktree,
    })
}
/// A login shell, or one that runs `command` first and stays open after it, the way a
/// resumed conversation starts, so its output stays readable and the pane stays usable.
pub(super) fn split_argv(shell: &str, command: &[String]) -> Vec<String> {
    use fibo_platform::shell;
    let command = match command {
        [] => return shell::stay(shell),
        // One argument is a command line already, `&&` and pipes included.
        [line] => line.clone(),
        words => words
            .iter()
            .map(|w| shell::quote(w))
            .collect::<Vec<_>>()
            .join(" "),
    };
    shell::run_then_stay(shell, &command, None)
}
/// Closes a pane as its × does: the tab goes with its last pane, the program ends, and
/// `events` reports `terminal_exited`.
pub(super) fn close(a: Args) -> io::Result<()> {
    let w = workspace(&a.socket)?;
    let needle = a.arg(0, t!("终端"))?;
    // An exited pane still shows; close it by its full id.
    let id = match w.terminal_tab(needle) {
        Some(_) => needle.to_owned(),
        None => resolve(&w, needle)?,
    };
    if w.terminal_tab(&id).is_none() {
        return Err(io::Error::other(t!("这个终端没有摆在任何画面里")));
    }
    // Before the close ends its program: a killed Agent exits 1 and would read 出错了.
    if a.has("done") {
        for s in &w.agent_sessions {
            if s.terminal.as_deref() != Some(id.as_str())
                || matches!(s.outcome, Outcome::Completed | Outcome::Abandoned)
            {
                continue;
            }
            let done = Request::Edit {
                request: Some(RequestId::fresh()),
                edit: Edit::SetOutcome {
                    id: s.id.clone(),
                    outcome: Outcome::Completed,
                    seen: None,
                },
            };
            deliver(&a.socket, &done, PATIENCE).into_result()?;
        }
    }
    let close = Request::Edit {
        request: Some(RequestId::fresh()),
        edit: Edit::ClosePane { terminal: id },
    };
    match deliver(&a.socket, &close, PATIENCE).into_result()? {
        Reply::Workspace(_) => Ok(()),
        other => Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
}

#[cfg(test)]
mod tests {
    use fibo_core::agent::Agent;
    use fibo_core::layout::{Axis, Layout};

    /// The fourth pane of a 100×30 side tab (v0.1.6: OpenCode never drew its input box
    /// there) is too small for an Agent; the second still fits.
    #[test]
    fn an_agent_is_not_started_in_a_pane_too_small_for_it() {
        let (cols, rows) = Layout::split_room(25, 30, Axis::Down, 5000).unwrap();
        assert!(
            Layout::agent_pane_fits(cols, rows).is_err(),
            "{cols}×{rows}"
        );
        assert!(Layout::agent_pane_fits(25, 30).is_err(), "25 columns");
        let (cols, rows) = Layout::split_room(100, 30, Axis::Right, 5000).unwrap();
        assert!(Layout::agent_pane_fits(cols, rows).is_ok(), "{cols}×{rows}");
    }

    /// The side tab is named for what runs in it, not for the Agent that asked.
    #[test]
    fn a_side_tab_is_named_for_the_agent_it_starts() {
        let name = |c: &[&str]| {
            let c: Vec<String> = c.iter().map(|s| s.to_string()).collect();
            Agent::named_in_command(&c).map(Agent::name)
        };
        assert_eq!(
            name(&[Agent::Codex.command().as_str()]),
            Some(Agent::Codex.name())
        );
        assert_eq!(
            name(&["command claude --permission-mode default"]),
            Some(Agent::Claude.name())
        );
        assert_eq!(
            name(&["X=$(uuidgen) codex --port 0"]),
            Some(Agent::Codex.name())
        );
        assert_eq!(name(&["npm", "run", "dev"]), None);
        assert_eq!(name(&[]), None);
    }
}
