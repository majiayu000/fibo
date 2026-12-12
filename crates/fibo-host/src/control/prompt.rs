//! `fibo send`, `prompt` and `wait`: typing into a terminal and waiting on its Agent.
use super::*;

pub(super) fn send(a: Args) -> io::Result<()> {
    let w = workspace(&a.socket)?;
    let id = resolve(&w, a.arg(0, t!("终端"))?)?;
    let text = a.text(1)?;
    if let Some(note) = super::keys::startup_menu(&a.socket, &id)? {
        return Err(io::Error::other(note));
    }
    expect_ok(rpc(
        &a.socket,
        &Request::SendText {
            session: None,
            id,
            text,
            submit: a.has("enter"),
        },
    )?)
}
pub(super) fn prompt(a: Args) -> io::Result<()> {
    let w = workspace(&a.socket)?;
    let id = resolve(&w, a.arg(0, t!("终端"))?)?;
    let text = a.text(1)?;
    // Before any conversation there is no Agent to read yet, only its menu.
    if let Some(note) = super::keys::startup_menu(&a.socket, &id)? {
        return Err(io::Error::other(note));
    }
    let session = w.current_agent(&id).ok_or_else(|| {
        io::Error::other(t!(
            "这个终端里没有可识别的 Agent 对话；发给 shell 请用 send"
        ))
    })?;
    let phase_before = phase(&w, &id);
    // Typing into an approval or a choice would answer it, so refuse.
    if phase_before == Phase::Waiting && !a.has("force") {
        return Err(io::Error::other(t!(
            "Agent 正在等你回答，没有发送；请先处理审批，普通问题可用 --force 代答"
        )));
    }
    // Enter can steer the current turn or queue input for the next one. Only
    // the former can finish this prompt without a different turn key.
    let steer = if a.has("wait")
        && phase_before == Phase::Working
        && fibo_host::agent_adapter(session.runtime)
            .turn_keys()
            .is_some_and(|k| k.steer == b"\r")
    {
        w.content
            .get(&session.id)
            .filter(|c| !c.asks.iter().any(|q| q.text == text))
            .and_then(|c| c.asks.last())
            .map(|q| (text.clone(), q))
    } else {
        None
    };
    expect_ok(rpc(
        &a.socket,
        &Request::SendText {
            session: Some(session.id.clone()),
            id: id.clone(),
            text,
            submit: true,
        },
    )?)?;
    if a.has("wait") {
        let timeout = Duration::from_secs(a.number("timeout", 1800)?);
        let before = BeforePrompt {
            session: &session.id,
            prior_turn: w.current_turn(&session.id),
            phase: phase_before,
            steer,
            waiting_episode: w.content.get(&session.id).map_or(0, |c| c.waiting_episode),
        };
        let done = wait(
            &a.socket,
            &id,
            &[Phase::Idle, Phase::Waiting],
            timeout,
            Some(before),
        )?;
        println!("{}", done.name());
    }
    Ok(())
}
pub(super) fn wait_cmd(a: Args) -> io::Result<()> {
    let w = workspace(&a.socket)?;
    let id = resolve(&w, a.arg(0, t!("终端"))?)?;
    let target = match a.value("until").unwrap_or("idle") {
        "idle" => Phase::Idle,
        "waiting" => Phase::Waiting,
        "working" => Phase::Working,
        other => {
            return Err(io::Error::other(t!(
                "--until 只接受 idle|waiting|working，不是 {other}",
                other
            )))
        }
    };
    let timeout = Duration::from_secs(a.number("timeout", 1800)?);
    let done = wait(&a.socket, &id, &[target], timeout, None)?;
    println!("{}", done.name());
    Ok(())
}

struct BeforePrompt<'a> {
    session: &'a str,
    prior_turn: Option<&'a str>,
    phase: Phase,
    steer: Option<(String, &'a fibo_core::content::Quote)>,
    waiting_episode: u32,
}

impl BeforePrompt<'_> {
    fn finished_steer(&self, w: &Workspace, id: &str) -> bool {
        let Some((sent, previous)) = &self.steer else {
            return false;
        };
        if self.prior_turn.is_none()
            || w.current_turn(self.session) != self.prior_turn
            || !matches!(status(w, id), Some(Status::Review | Status::Background))
        {
            return false;
        }
        // Idle alone also covers interruptions. An ended review or background
        // turn must have exactly one new ask after the one we observed.
        let Some(c) = w
            .content
            .get(self.session)
            .filter(|c| c.ended_turn().is_some())
        else {
            return false;
        };
        let [.., prior, latest] = c.asks.as_slice() else {
            return false;
        };
        prior == *previous
            && !prior.source.path.is_empty()
            && latest.source.path == prior.source.path
            && latest.source.inode == prior.source.inode
            && latest.source.offset > prior.source.offset
            && latest.text == *sent
    }

    fn progressed(&self, w: &Workspace, id: &str, now: Phase) -> io::Result<bool> {
        if w.current_agent(id).map(|s| s.id.as_str()) != Some(self.session) {
            return Err(io::Error::other(t!("等待中的对话已离开这个终端")));
        }
        if w.current_turn(self.session)
            .is_some_and(|turn| Some(turn) != self.prior_turn)
        {
            return Ok(true);
        }
        // A force-answer can continue and finish inside the same turn. A new
        // question can also arrive between polls, replacing the old one.
        Ok(match self.phase {
            Phase::Idle => matches!(now, Phase::Working | Phase::Waiting),
            Phase::Waiting => {
                matches!(now, Phase::Working | Phase::Idle)
                    || w.content
                        .get(self.session)
                        .is_some_and(|c| c.waiting_episode > self.waiting_episode)
            }
            // The Agent may have been busy when we sent the message. A
            // question that appeared since then still needs attention.
            Phase::Working => {
                now == Phase::Waiting || now == Phase::Idle && self.finished_steer(w, id)
            }
            Phase::None => false,
        })
    }
}

/// Plain wait observes a state, even one the Agent is already in. When waiting
/// on a submission, the old turn's refreshed timestamp does not show progress.
fn wait(
    socket: &Path,
    id: &str,
    targets: &[Phase],
    timeout: Duration,
    before_prompt: Option<BeforePrompt<'_>>,
) -> io::Result<Phase> {
    const GRACE: Duration = Duration::from_secs(20);
    let since = Instant::now();
    let mut started = before_prompt.is_none();
    loop {
        let w = workspace(socket)?;
        if !w
            .terminals
            .iter()
            .any(|t| t.id == id && t.state == ProcessState::Running)
        {
            return Err(io::Error::other(t!("终端已退出")));
        }
        let now = phase(&w, id);
        if let Some(before) = &before_prompt {
            started |= before.progressed(&w, id, now)?;
        }
        if targets.contains(&now) && (started || now == Phase::Idle && since.elapsed() >= GRACE) {
            return Ok(now);
        }
        // A shell with no Agent never gets there: say so instead of sitting out the
        // timeout (30 minutes by default). An Agent just started gets the grace to show up.
        if now == Phase::None && since.elapsed() >= GRACE.min(timeout) {
            return Err(io::Error::other(t!(
                "这个终端里没有可识别的 Agent 对话；等 shell 里的命令请用 fibo read 看画面"
            )));
        }
        if since.elapsed() >= timeout {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                t!("等待超时，当前 {phase}", phase = now.name()),
            ));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[cfg(test)]
#[path = "prompt_tests.rs"]
mod tests;
