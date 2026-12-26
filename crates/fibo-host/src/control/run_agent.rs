//! `fibo run`: starting an Agent beside the caller and handing it a task.
use super::open::open;
use super::*;

/// `split`: a new shell beside a terminal, in its
/// tab, in the directory that shell is in now. New panes only go right or down, so the
/// pane the user started in keeps the top-left corner. A tab that already has four panes,
/// or a split that would leave a half too small, sends the pane to a side tab named after
/// that terminal instead (`--here` refuses then; `--tab` always goes there). The
/// workbench shows it as soon as it next reads the host and never moves the keyboard or
/// the shown tab for it.
/// `fibo run <agent> <任务|->`: starts an Agent for the terminal calling, hands it the
/// task once its input is ready, and has the host report each turn it ends back into the
/// caller's input. The new terminal goes to the caller's side tab unless `--split`.
pub(super) fn run_agent(a: Args) -> io::Result<()> {
    use fibo_core::agent::Agent;
    let key = a.arg(0, "Agent")?.to_lowercase();
    let agent = Agent::all()
        .into_iter()
        .find(|g| agent_label(*g) == key || g.executable() == key)
        .ok_or_else(|| {
            let known: Vec<String> = Agent::all().into_iter().map(agent_label).collect();
            let sep = t!("、");
            io::Error::other(t!(
                "不认识的 Agent：{key}；可选：{known}",
                key,
                known = known.join(sep)
            ))
        })?;
    let task = a.text(1)?;
    if task.trim().is_empty() {
        return Err(io::Error::other(t!("任务是空的")));
    }
    let before = workspace(&a.socket)?;
    let from = match a.value("from") {
        Some(from) => from.to_owned(),
        None => super::todo::own_terminal(&before).ok_or_else(|| {
            io::Error::other(t!(
                "不在 Fibo 终端里：用 --from <终端> 说要开在谁旁边、汇报给谁"
            ))
        })?,
    };
    let parent = resolve(&before, &from)?;
    let timeout = Duration::from_secs(a.number("timeout", 90)?);
    let worktree = a
        .has("worktree")
        .then(|| a.value("worktree").unwrap_or(&task));
    let opened = match super::open_space::asked(&before, &a, &parent)? {
        Some(space) => super::open_space::open(&a, &before, &space, agent, worktree)?,
        None => open(&a, &parent, &[agent.command()], !a.has("split"), worktree)?,
    };
    let report = if a.has("no-report") {
        false
    } else {
        let attach = before
            .current_agent(&parent)
            .ok_or_else(|| io::Error::other(t!("当前终端没有可接收汇报的 Agent 对话")))
            .and_then(|session| {
                expect_ok(rpc(
                    &a.socket,
                    &Request::ReportToSession {
                        child: opened.id.clone(),
                        parent: parent.clone(),
                        parent_session: session.id.clone(),
                    },
                )?)
            });
        if let Err(e) = attach {
            eprintln!(
                "{}",
                t!(
                    "自动汇报未设置：{e}；用 fibo read {id} 看子终端",
                    e,
                    id = opened.id
                )
            );
            false
        } else {
            true
        }
    };
    if let Err(e) = hand_over(&a.socket, agent, &opened.id, &task, timeout) {
        // No such command: what is left is an empty shell nobody asked for. A worktree made for
        // it keeps its terminal, the one place that says where it is.
        if e.kind() == io::ErrorKind::NotFound && opened.worktree.is_none() {
            let close = Request::Edit {
                request: Some(RequestId::fresh()),
                edit: Edit::ClosePane {
                    terminal: opened.id.clone(),
                },
            };
            if deliver(&a.socket, &close, PATIENCE).into_result().is_ok() {
                return Err(e);
            }
        }
        return Err(io::Error::other(t!(
            "{e}（终端 {id} 留着，fibo read {id} 看画面）",
            e,
            id = opened.id
        )));
    }
    if a.has("json") {
        let mut reply = serde_json::json!({
            "id": opened.id,
            "agent": agent_label(agent),
            "tab": opened.tab,
            "tab_title": opened.tab_title,
            "beside": opened.beside,
            "report_to": report.then_some(&parent),
        });
        if let Some(worktree) = opened.worktree {
            reply["worktree"] = worktree.into();
        }
        println!("{reply}");
    } else {
        println!("{}", opened.id);
        let place = if opened.beside.is_some() {
            t!("开在旁边").to_owned()
        } else if a.value("space").is_some() {
            t!(
                "开在空间「{space}」的新标签（不切换用户的画面）",
                space = opened.tab_title
            )
        } else {
            t!(
                "开在「{tab}」标签（不切换用户的画面）",
                tab = opened.tab_title
            )
        };
        let back = if report {
            t!("；它每结束一轮，结果会以 <fibo from=…> 自动发回你的输入框，不用轮询")
        } else {
            ""
        };
        eprintln!(
            "{}",
            t!(
                "{agent} 已经收到任务，{place}{back}",
                agent = agent.name(),
                place,
                back
            )
        );
    }
    Ok(())
}
/// Types `text` into the Agent starting in `id` once its input box shows and the screen
/// has held still, as the workbench does with a todo's text.
fn hand_over(
    socket: &Path,
    agent: fibo_core::agent::Agent,
    id: &str,
    text: &str,
    timeout: Duration,
) -> io::Result<()> {
    use fibo_core::terminal::command_missing;
    let started = Instant::now();
    let mut last = String::new();
    let mut still = 0;
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let tail = match rpc(
            socket,
            &Request::ReadScreen {
                id: id.into(),
                rows: 40,
            },
        )? {
            Reply::Text(text) => text.trim_end().to_owned(),
            other => return Err(io::Error::other(format!("unexpected reply: {other:?}"))),
        };
        if command_missing(&tail) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                t!("找不到这个 Agent 的命令，没有交任务"),
            ));
        }
        if tail == last {
            still += 1;
        } else {
            last = tail;
            still = 0;
        }
        if still >= 2 && agent.input_ready(&last) {
            // What the host keeps of it from now on (`Request::HandingOver`): this task is the
            // first message, though typed in rather than on the command line. A screen cannot
            // say which conversation that is: Codex 0.172 logs a first prompt seconds after
            // Enter, and the same task run again where a pane just ran it draws the old
            // conversation's very prompt first (v0.1.4 RC2 walk, 2026-11-25). A host before
            // it refuses it; the task still goes in.
            let _ = rpc(
                socket,
                &Request::HandingOver {
                    id: id.into(),
                    start: fibo_core::model::AgentStart::new(agent, Some(text.to_owned())),
                },
            )
            .and_then(expect_ok);
            return expect_ok(rpc(
                socket,
                &Request::SendText {
                    session: None,
                    id: id.into(),
                    text: text.into(),
                    submit: true,
                },
            )?);
        }
        if started.elapsed() >= timeout {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                t!("Agent 一直没有出现输入框（可能停在登录、信任目录或更新提示上），没有交任务"),
            ));
        }
    }
}
