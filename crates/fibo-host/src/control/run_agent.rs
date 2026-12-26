//! `fibo run`: starting an Agent beside the caller and handing it a task.
use super::open::{open, Opened};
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
    let result = hand_over(&a.socket, agent, &opened.id, &task, timeout);
    finish_handoff(&a.socket, &opened, result)?;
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

enum Handoff {
    Sent,
    MissingCommand,
}

fn finish_handoff(socket: &Path, opened: &Opened, result: io::Result<Handoff>) -> io::Result<()> {
    let e = match result {
        Ok(Handoff::Sent) => return Ok(()),
        // The socket itself can disappear during a host restart. Even NotFound from a read
        // or send says nothing about the program running in this terminal.
        Err(e) => e,
        Ok(Handoff::MissingCommand) => {
            let e = io::Error::new(
                io::ErrorKind::NotFound,
                t!("找不到这个 Agent 的命令，没有交任务"),
            );
            // Keep a worktree's terminal: it is the one place that says where it is.
            if opened.worktree.is_none() {
                let close = Request::Edit {
                    request: Some(RequestId::fresh()),
                    edit: Edit::ClosePane {
                        terminal: opened.id.clone(),
                    },
                };
                if deliver(socket, &close, PATIENCE).into_result().is_ok() {
                    return Err(e);
                }
            }
            e
        }
    };
    Err(io::Error::other(t!(
        "{e}（终端 {id} 留着，fibo read {id} 看画面）",
        e,
        id = opened.id
    )))
}

/// Unlike a handoff warning, closing a pane needs a shell diagnostic naming this exact
/// command. A login script can complain about an unrelated program on the same screen.
fn missing_command(tail: &str, spec: &fibo_core::agent::AgentSpec) -> bool {
    // A launch template can recover from a failed first command and still start the CLI.
    if spec.start != spec.executable {
        return false;
    }
    let executable = spec.executable.as_str();
    tail.lines()
        .rev()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(4)
        .any(|line| {
            let Some((shell, message)) = line.split_once(": ") else {
                return false;
            };
            let shell = shell
                .rsplit('/')
                .next()
                .unwrap_or(shell)
                .trim_start_matches('-');
            let name = match shell {
                "zsh" | "zsh:1" => message.strip_prefix("command not found: "),
                "bash" => message
                    .strip_prefix("line 1: ")
                    .unwrap_or(message)
                    .strip_suffix(": command not found"),
                "fish" => message.strip_prefix("Unknown command: "),
                _ => None,
            };
            name == Some(executable)
        })
}

/// Types `text` into the Agent starting in `id` once its input box shows and the screen
/// has held still, as the workbench does with a todo's text.
fn hand_over(
    socket: &Path,
    agent: fibo_core::agent::Agent,
    id: &str,
    text: &str,
    timeout: Duration,
) -> io::Result<Handoff> {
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
        if agent
            .spec()
            .is_some_and(|spec| missing_command(&tail, spec))
        {
            return Ok(Handoff::MissingCommand);
        }
        if tail == last {
            still += 1;
        } else {
            last = tail;
            still = 0;
        }
        // An ambiguous command failure can leave us at a shell prompt that also uses ❯.
        // Wait for it to clear before typing the task, even when it cannot justify a close.
        if still >= 2 && !fibo_core::terminal::command_missing(&last) && agent.input_ready(&last) {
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
            expect_ok(rpc(
                socket,
                &Request::SendText {
                    session: None,
                    id: id.into(),
                    text: text.into(),
                    submit: true,
                },
            )?)?;
            return Ok(Handoff::Sent);
        }
        if started.elapsed() >= timeout {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                t!("Agent 一直没有出现输入框（可能停在登录、信任目录或更新提示上），没有交任务"),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::agent::Agent;

    #[test]
    fn a_missing_first_command_cannot_close_a_fallback_that_started() {
        let mut spec = Agent::Codex.spec().unwrap().clone();
        spec.executable = "alpha".into();
        spec.start = "alpha || /opt/bin/alpha".into();
        assert!(!missing_command("zsh: command not found: alpha\n› ", &spec));
    }

    #[test]
    fn the_shell_must_name_the_exact_executable_near_the_prompt() {
        let direct = |line: &str, name: &str| {
            let mut spec = Agent::Codex.spec().unwrap().clone();
            spec.executable = name.to_owned();
            spec.start = name.to_owned();
            missing_command(line, &spec)
        };
        for line in [
            "zsh: command not found: codex",
            "zsh:1: command not found: codex",
            "/bin/bash: codex: command not found",
            "bash: line 1: codex: command not found",
            "fish: Unknown command: codex",
        ] {
            assert!(direct(line, "codex"), "{line}");
            assert!(!direct(line, "code"), "{line}");
            assert!(!direct(line, "codex-helper"), "{line}");
            assert!(!direct(&format!("{line}\na\nb\nc\nd"), "codex"));
        }
        assert!(!direct("startup log: command not found: codex", "codex"));
    }

    fn assert_absent(result: &io::Result<Handoff>) {
        let error = result.as_ref().err().expect("no host at the socket");
        assert!(fibo_core::delivery::host_absent(error), "{error}");
        if cfg!(unix) {
            assert_eq!(error.kind(), io::ErrorKind::NotFound);
        }
    }

    #[test]
    fn a_socket_lost_while_sending_keeps_the_terminal() {
        use super::super::prompt::tests::with_host;
        let socket = std::sync::OnceLock::<PathBuf>::new();
        with_host(
            |request| match request {
                Request::ReadScreen { .. } => Reply::Text("› ".into()),
                Request::HandingOver { .. } => {
                    let path = socket.get().unwrap();
                    std::fs::rename(path, path.with_extension("unavailable")).unwrap();
                    Reply::Ok
                }
                request => panic!("unexpected request: {request:?}"),
            },
            |dir| {
                let path = socket.get_or_init(|| dir.join("workbench.sock"));
                let opened = child();
                // The fixture wakes its listener at the original name, even on panic.
                let result = std::panic::catch_unwind(|| {
                    hand_over(
                        path,
                        Agent::Codex,
                        &opened.id,
                        "work",
                        Duration::from_secs(5),
                    )
                });
                let restored = std::fs::rename(path.with_extension("unavailable"), path);
                let result = result.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
                restored.unwrap();
                assert_absent(&result);
                let error = finish_handoff(path, &opened, result).unwrap_err();
                assert!(error.to_string().contains(&opened.id));
            },
        );
    }

    fn child() -> Opened {
        Opened {
            id: "child".into(),
            tab: None,
            tab_title: String::new(),
            beside: None,
            overflow: None,
            worktree: None,
        }
    }

    #[test]
    fn a_returning_host_only_gets_a_close_for_the_missing_agent_without_a_worktree() {
        use super::super::prompt::tests::with_host;
        let mut opened = child();
        for (screen, worktree, should_close) in [
            (None, false, false),
            (
                Some("zsh: command not found: helper\nStarting codex"),
                false,
                false,
            ),
            (Some("bash: codex-helper: command not found"), false, false),
            (Some("zsh: command not found: codex"), true, false),
            (Some("zsh: command not found: codex"), false, true),
        ] {
            opened.worktree = worktree.then(|| "worktree".into());
            let mut closed = false;
            let error = with_host(
                |request| match request {
                    Request::ReadScreen { .. } => Reply::Text(screen.unwrap().into()),
                    Request::Edit {
                        edit: Edit::ClosePane { terminal },
                        ..
                    } => {
                        assert_eq!(terminal, opened.id);
                        closed = true;
                        Reply::Ok
                    }
                    request => panic!("unexpected request: {request:?}"),
                },
                |dir| {
                    let socket = dir.join("workbench.sock");
                    let absent = dir.join("disconnected.sock");
                    let read_at = if screen.is_none() { &absent } else { &socket };
                    let result =
                        hand_over(read_at, Agent::Codex, &opened.id, "work", Duration::ZERO);
                    if screen.is_none() {
                        assert_absent(&result);
                        // A missing socket can also report ConnectionRefused. Exercise
                        // NotFound on every platform, including where the socket did not.
                        let missing = Err(io::ErrorKind::NotFound.into());
                        let error = finish_handoff(&socket, &opened, missing).unwrap_err();
                        assert!(error.to_string().contains(&opened.id));
                    }
                    finish_handoff(&socket, &opened, result).unwrap_err()
                },
            );
            assert_eq!(closed, should_close, "{screen:?}, {worktree}");
            assert_eq!(error.to_string().contains(&opened.id), !should_close);
        }
    }
}
