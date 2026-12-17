//! Phone controls stay attached to the conversation and turn shown when the user acted.
use super::*;
use fibo_core::modes::ModeRequest;

pub(in crate::host) fn session<'w>(
    workspace: &'w Workspace,
    terminal: &str,
    target: &ControlTarget,
) -> io::Result<&'w AgentSession> {
    let ControlTarget { session, turn } = target;
    workspace
        .current_agent(terminal)
        .filter(|s| {
            s.id == *session && workspace.current_turn(&s.id).unwrap_or_default() == turn.as_str()
        })
        .ok_or_else(|| io::Error::other(t!("终端中的对话或轮次已变，请看一下再操作")))
}

/// Checks again on the writer thread, which may have had earlier input to drain.
pub(super) fn write(
    shared: &Shared,
    input: &Input,
    id: &str,
    target: Option<&ControlTarget>,
    bytes: impl Into<Vec<u8>>,
    require_working: bool,
) -> io::Result<()> {
    let Some(target) = target.cloned() else {
        return input.write(bytes);
    };
    let weak = Arc::downgrade(shared);
    let id = id.to_owned();
    input.write_checked(bytes, move || {
        let shared = weak
            .upgrade()
            .ok_or_else(|| io::Error::other("host closed"))?;
        let host = lock(&shared)?;
        let session = session(&host.workspace, &id, &target)?;
        if require_working {
            let state = fibo_core::status::of(&host.workspace, session, fibo_core::content::now());
            if state.phase() != fibo_core::status::Phase::Working {
                return Err(io::Error::other(t!("这一轮已经结束，没有发出按键")));
            }
        }
        Ok(())
    })
}

pub(super) fn run(
    shared: &Shared,
    id: String,
    target: ControlTarget,
    action: AgentControl,
) -> io::Result<Reply> {
    match action {
        AgentControl::Interrupt { run } => {
            stop::interrupt(shared, &id, &target, run).map(|()| Reply::Ok)
        }
        AgentControl::AwaitInterrupt { run } => stop::await_interrupt(shared, &id, &target, run),
        AgentControl::SendNow => send_queued_turn(shared, &id, &target).map(|()| Reply::Ok),
        AgentControl::ModeOptions(kind) => {
            modes::run(shared, ModeRequest::Options { id, kind }, Some(&target))
        }
        AgentControl::SetMode {
            kind,
            choice,
            allow_full,
        } => modes::run(
            shared,
            ModeRequest::Set {
                id,
                kind,
                choice,
                allow_full,
            },
            Some(&target),
        ),
    }
}
