use super::*;
use fibo_core::protocol::{CONTROL, Reply, Request, receive, send};

/// What keeps the forward: `ssh -L` to its socket, or `fibo remote dial` through the relay.
fn forward_argv(forward: &Forward, via: Via) -> io::Result<Vec<String>> {
    let listen = ssh_pending(&forward.local);
    if via == Via::Relay {
        return relay_argv(forward, &crate::lifecycle::host_program()?);
    }
    forward.spec.validate_host()?;
    let mut argv = forward.spec.ssh_options("-N");
    argv.extend([
        // A workspace is JSON and goes whole on each change: compressed, a slow link
        // carries it several times faster.
        "-o".into(),
        "Compression=yes".into(),
        // The child we supervise must own the listener whose proof we read. A
        // configured multiplexing master could leave it behind after this child exits.
        "-o".into(),
        "ControlPath=none".into(),
        "-o".into(),
        "ExitOnForwardFailure=yes".into(),
        "-o".into(),
        "StreamLocalBindUnlink=yes".into(),
        "-L".into(),
        format!(
            "{}:{}",
            listen.display(),
            crate::sync::lock(&forward.remote)
        ),
        "--".into(),
        forward.spec.host.clone(),
    ]);
    Ok(argv)
}

pub(super) fn relay_argv(forward: &Forward, program: &Path) -> io::Result<Vec<String>> {
    let expected = crate::sync::lock(&forward.ids)[slot(Via::Relay)]
        .clone()
        .ok_or_else(|| io::Error::other("relay machine identity missing"))?;
    let mut argv = vec![
        program.display().to_string(),
        "remote".into(),
        "dial".into(),
        "--machine".into(),
        forward.spec.host.clone(),
        "--listen".into(),
        forward.listen(Via::Relay).display().to_string(),
    ];
    if !expected.is_empty() {
        argv.extend(["--expect-machine-id".into(), expected]);
    }
    if let Some(preferred) = *crate::sync::lock(&forward.preferred_relay) {
        argv.extend(["--prefer-relay".into(), preferred.to_string()]);
    }
    Ok(argv)
}

/// Keeps the way `via` going: what is not known of it yet asked first, ended again when the
/// two ways turn out to be two machines.
pub(super) fn ready(forward: &Forward, via: Via) -> io::Result<()> {
    if forward.ways.is_none() {
        return Ok(());
    }
    if via == Via::Ssh && crate::sync::lock(&forward.remote).is_empty() {
        let answer = forward.ask(via)?;
        forward.learn(via, answer)?;
    }
    if via == Via::Relay && crate::sync::lock(&forward.ids)[slot(via)].is_none() {
        let answer = forward.ask(via)?;
        forward.learn(via, answer)?;
    }
    Ok(())
}

/// Runs the way `via` (`ssh -L` or `fibo remote dial`) and starts it again after it ends,
/// waiting longer each time it ends quickly, until `stop` takes it.
pub(super) fn supervise(forward: &Forward, via: Via, initial: Option<About>) {
    if let Some(result) = initial.and_then(|rx| rx.recv().ok()) {
        match result {
            Ok(answer) if !forward.stopped.load(Ordering::Acquire) => {
                if forward.learn(via, answer).is_err() {
                    return;
                }
            }
            Err(e) => {
                if let Some(ways) = &forward.ways {
                    ways.failed(via, e.to_string());
                }
            }
            _ => return,
        }
    }
    let mut backoff = Duration::from_millis(500);
    let mut opened = false;
    let slot = &forward.children[slot(via)];
    while !forward.stopped.load(Ordering::Acquire) {
        if via == Via::Relay
            && forward
                .ways
                .as_ref()
                .is_some_and(|ways| ways.relay_rejected())
        {
            return;
        }
        if let Err(e) = ready(forward, via) {
            log::warn!("forward {} {}: {e}", forward.spec.host, via.word());
            if let Some(ways) = &forward.ways {
                ways.failed(via, e.to_string());
            }
            std::thread::sleep(BACKOFF_MAX);
            continue;
        }
        let argv = match forward_argv(forward, via) {
            Ok(argv) => argv,
            Err(e) => {
                log::warn!("forward {}: {e}", forward.spec.host);
                std::thread::sleep(BACKOFF_MAX);
                continue;
            }
        };
        let mut command = Command::new(&argv[0]);
        command
            .args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // A window that crashes leaves its forwards behind; TERM must still end them.
        fibo_platform::process::takes_term(&mut command);
        fibo_platform::process::no_console(&mut command);
        let started = Instant::now();
        {
            let mut slot = crate::sync::lock(slot);
            if forward.stopped.load(Ordering::Acquire)
                || (via == Via::Relay
                    && forward
                        .ways
                        .as_ref()
                        .is_some_and(|ways| ways.relay_rejected()))
            {
                return;
            }
            match command.spawn() {
                Ok(child) => *slot = Some(child),
                Err(e) => {
                    log::warn!("forward {} {}: {e}", forward.spec.host, via.word());
                    drop(slot);
                    std::thread::sleep(BACKOFF_MAX);
                    continue;
                }
            }
        }
        if via == Via::Ssh {
            if let Err(error) = admit_ssh(forward, opened) {
                if let Some(mut child) = crate::sync::lock(slot).take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                let _ = routes::clear_socket_names(&ssh_pending(&forward.local), false);
                if error.kind() == io::ErrorKind::PermissionDenied {
                    *crate::sync::lock(&forward.ssh_problem) = Some(error.to_string());
                }
                if let Some(ways) = &forward.ways {
                    ways.failed(via, error.to_string());
                }
                log::warn!("forward {} {}: {error}", forward.spec.host, via.word());
                std::thread::sleep(backoff);
                backoff = (backoff * 2).min(BACKOFF_MAX);
                continue;
            }
            opened = true;
            *crate::sync::lock(&forward.ssh_problem) = None;
        }
        // Waits for it to end without holding the lock, so `stop` can take it meanwhile.
        loop {
            std::thread::sleep(Duration::from_millis(250));
            let mut slot = crate::sync::lock(slot);
            let Some(child) = slot.as_mut() else {
                return;
            };
            if !matches!(child.try_wait(), Ok(None)) {
                *slot = None;
                break;
            }
        }
        backoff = if started.elapsed() > BACKOFF_MAX {
            Duration::from_millis(500)
        } else {
            (backoff * 2).min(BACKOFF_MAX)
        };
        std::thread::sleep(backoff);
    }
}

pub(super) fn ssh_pending(local: &Path) -> PathBuf {
    local.with_file_name("ssh-next")
}

const IDENTITY_WAIT: Duration = Duration::from_secs(3);

fn live_ssh(child: &mut Option<Child>) -> io::Result<u32> {
    let child = child.as_mut().ok_or(io::ErrorKind::Interrupted)?;
    if child.try_wait()?.is_some() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    Ok(child.id())
}

fn read_machine_id(stream: &mut local::Stream) -> io::Result<Option<String>> {
    match receive::<Reply>(stream)? {
        Reply::Text(id) if !id.is_empty() => Ok(Some(id)),
        Reply::Error(_) => Ok(None),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "machine identity reply missing",
        )),
    }
}

pub(super) fn probe_identity(
    mut stream: local::Stream,
    first_ssh_only: bool,
    reconnect: impl FnOnce() -> io::Result<local::Stream>,
) -> io::Result<Option<String>> {
    let instance = routes::greet(&mut stream, IDENTITY_WAIT)?;
    send(&mut stream, CONTROL, &Request::MachineId)?;
    let error = match read_machine_id(&mut stream) {
        Err(error)
            if first_ssh_only
                && error.kind() == io::ErrorKind::UnexpectedEof
                && !instance.is_empty() =>
        {
            error
        }
        result => return result,
    };

    // Fibo 0.1.3 closes a control connection on an unknown request. Require
    // the same host process to actually serve a read on the same SSH listener.
    let mut again = reconnect()?;
    if routes::greet(&mut again, IDENTITY_WAIT)? != instance {
        return Err(error);
    }
    send(&mut again, CONTROL, &Request::RecognitionStatus)?;
    if !matches!(receive::<Reply>(&mut again)?, Reply::Recognition(_)) {
        return Err(error);
    }
    // A current host may have lost its first reply. It still has to match
    // MachineId if it can provide it. Hello.instance never pins future children.
    send(&mut again, CONTROL, &Request::MachineId)?;
    match read_machine_id(&mut again) {
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
        result => result,
    }
}

/// Only an SSH child whose own channel identified the original runtime can listen
/// at a path which the window may be retrying. A fresh SSH-only listener can serve
/// an older host once, after verifying it is actually serving the protocol.
fn admit_ssh(forward: &Forward, opened: bool) -> io::Result<()> {
    let pending = ssh_pending(&forward.local);
    let child = &forward.children[slot(Via::Ssh)];
    let pid = live_ssh(&mut crate::sync::lock(child))?;
    let connect = || {
        if forward.stopped.load(Ordering::Acquire)
            || live_ssh(&mut crate::sync::lock(child))? != pid
        {
            return Err(io::ErrorKind::Interrupted.into());
        }
        local::Stream::connect(&pending)
    };
    let until = Instant::now() + STARTUP_WAIT;
    let stream = loop {
        match connect() {
            Ok(stream) => break stream,
            Err(error) if error.kind() == io::ErrorKind::Interrupted || Instant::now() >= until => {
                return Err(error);
            }
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let actual = probe_identity(stream, !opened && forward.ways.is_none(), connect)?;
    let mut child = crate::sync::lock(child);
    if forward.stopped.load(Ordering::Acquire) || live_ssh(&mut child)? != pid {
        return Err(io::ErrorKind::Interrupted.into());
    }
    accept_identity(forward, actual, opened)?;
    std::fs::rename(pending, forward.listen(Via::Ssh))
}

pub(super) fn accept_identity(
    forward: &Forward,
    actual: Option<String>,
    opened: bool,
) -> io::Result<()> {
    match actual {
        Some(actual) => {
            let expected = crate::sync::lock(&forward.ids)[slot(Via::Ssh)].clone();
            if expected.is_some_and(|id| !id.is_empty() && id != actual) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    t!("SSH 已指向另一台机器，此工作区的请求没有转发过去"),
                ));
            }
            // After an initial unproven connection, even a newly reported id cannot
            // prove it belongs to that first machine.
            if opened
                && forward
                    .info()
                    .as_ref()
                    .is_none_or(|info| info.machine.0.is_empty())
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    t!("SSH 无法确认是原来的机器，请重新打开这台机器"),
                ));
            }
            forward.learn_identity(Via::Ssh, &actual);
            if let Some(info) = forward.info().as_mut() {
                info.machine.0 = actual;
            }
        }
        None if !opened && forward.ways.is_none() => {
            // An older SSH-only host can serve its first view. Discovery did not
            // authenticate this channel's identity, even if it found an id elsewhere.
            if let Some(info) = forward.info().as_mut() {
                info.machine.0.clear();
            }
        }
        None => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                t!("SSH 无法确认是原来的机器，请重新打开这台机器"),
            ));
        }
    }
    Ok(())
}
