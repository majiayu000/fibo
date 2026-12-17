//! The window's 中断这一轮 and a phone's 停下 both target one working turn.
use super::*;
use fibo_core::status::Phase;

/// Give Codex time to redraw the footer after its log records the interrupt.
const BACKGROUND_AFTER: Duration = Duration::from_millis(1500);
const STOP_WAIT: Duration = Duration::from_secs(7);

fn changed() -> io::Error {
    io::Error::other(t!("无法确认原来的 Agent 和轮次，请刷新后再操作"))
}

fn execution(id: &str, target: &ControlTarget, token: String) -> io::Result<AgentRun> {
    let ControlTarget { session, turn } = target;
    if turn.is_empty() {
        return Err(changed());
    }
    Ok(AgentRun {
        terminal: id.into(),
        session: session.clone(),
        token,
    })
}

/// Choose the key at the head of the PTY queue. Even an adapter's second Esc
/// must still belong to the same turn, execution and foreground job.
pub(super) fn interrupt(
    shared: &Shared,
    id: &str,
    target: &ControlTarget,
    token: String,
) -> io::Result<()> {
    let run = execution(id, target, token)?;
    let (terminal, presses) = {
        let host = lock(shared)?;
        let session = agent_control::session(&host.workspace, id, target)?;
        if host.run_process(&run).is_none() {
            return Err(changed());
        }
        let terminal = host.terminals.get(id).cloned().ok_or_else(changed)?;
        (
            terminal,
            crate::agents::adapter(session.runtime).interrupt_presses(),
        )
    };
    let input = lock(&terminal)?.input.clone();
    for n in 0..presses {
        if n > 0 {
            // Without a gap some CLIs read two presses as Alt-Esc.
            thread::sleep(Duration::from_millis(150));
        }
        let weak = Arc::downgrade(shared);
        let run = run.clone();
        let target = target.clone();
        let terminal = terminal.clone();
        input.write_from(move || {
            let shared = weak.upgrade().ok_or_else(changed)?;
            let id = run.terminal.as_str();
            let observed = agent_run::observe_run(lock(&shared)?, &run)?.ok_or_else(changed)?;
            let host = lock(&shared)?;
            if host.run_process(&run) != Some(observed)
                || !host
                    .terminals
                    .get(id)
                    .is_some_and(|t| Arc::ptr_eq(t, &terminal))
            {
                return Err(changed());
            }
            let facts = host.snapshot();
            let session = agent_control::session(&facts, id, &target)?;
            let state = fibo_core::status::of(&facts, session, fibo_core::content::now());
            if state.phase() != Phase::Working {
                if n > 0 {
                    return Ok(Vec::new());
                }
                return Err(io::Error::other(t!(
                    "Agent 现在是「{label}」，没有要中断的",
                    label = state.label()
                )));
            }
            let mut live = lock(&terminal)?;
            if !host.owns_input(id, &live) {
                return Err(changed());
            }
            let tail = live.vt.tail_text(usize::from(live.rows))?;
            let key = match crate::screen_ask::cancel_menu(&tail) {
                Some(menu) if n == 0 && menu.on_cancel => b"\r".as_slice(),
                Some(_) => {
                    return Err(io::Error::other(t!(
                        "画面上的菜单光标不在「Cancel task」上，没有替你选，请打开终端处理"
                    )))
                }
                None => {
                    let rules = crate::screen_rules::rules(session.runtime);
                    if crate::screen_rules::explain(rules, &tail).waiting()
                        || crate::screen_ask::trust_screen(&tail).is_some()
                        || crate::screen_ask::update_screen(&tail).is_some()
                    {
                        return Err(changed());
                    }
                    crate::agents::adapter(session.runtime).interrupt_key()
                }
            };
            live.input_at = Some(Instant::now());
            Ok(key.to_vec())
        })?;
    }
    Ok(())
}

/// Codex can interrupt its turn while leaving a command alive. Its /stop closes every
/// background terminal in the thread, including servers launched in earlier turns.
pub(super) fn await_interrupt(
    shared: &Shared,
    id: &str,
    target: &ControlTarget,
    token: String,
) -> io::Result<Reply> {
    let run = execution(id, target, token)?;
    let began = Instant::now();
    loop {
        let host = lock(shared)?;
        let w = host.snapshot();
        let session = agent_control::session(&w, id, target)?;
        if host.live_run(&run).is_none() {
            return Err(changed());
        }
        let state = fibo_core::status::of(&w, session, fibo_core::content::now());
        let ended = state.phase() != Phase::Working;
        let elapsed = began.elapsed();
        let background = crate::agents::adapter(session.runtime).interrupt_background();
        if (ended && (background.is_none() || elapsed >= BACKGROUND_AFTER)) || elapsed >= STOP_WAIT
        {
            if let Some(reports_running) = background {
                let terminal = host
                    .terminals
                    .get(id)
                    .ok_or_else(|| io::Error::other("terminal not found"))?;
                let live = lock(terminal)?;
                let tail = live.vt.tail_text(usize::from(live.rows))?;
                if reports_running(&tail) {
                    return Err(io::Error::other(if ended {
                        t!("回合已中断，Codex 仍有后台命令在运行。请打开终端查看")
                    } else {
                        t!("Codex 仍有后台命令在运行，请打开终端查看")
                    }));
                }
            }
            if ended {
                return Ok(Reply::Interrupted {
                    closed_background: false,
                });
            }
            return Err(io::Error::other(t!(
                "已发送中断，暂时还没确认停下。可以打开终端查看"
            )));
        }
        drop(host);
        std::thread::sleep(Duration::from_millis(200));
    }
}
