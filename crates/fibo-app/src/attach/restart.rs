//! A window attached to another machine taking a new way to it without a restart.
use super::*;

/// A forward to `host` the way machines.json says now, asked what it needs and not started.
pub(super) fn prepare(
    host: &str,
    local: PathBuf,
    attempt: &Attempt,
) -> io::Result<(Arc<Forward>, Option<About>)> {
    let spec = crate::machines::current(host);
    let both = spec.auto && crate::machines::relay_paired(host);
    let forward = Arc::new(Forward::new(spec, local, both));
    let relay = if both {
        prepare_both(&forward, attempt)?
    } else {
        let via = forward.spec.via;
        forward.learn(via, forward.ask(via)?)?;
        None
    };
    Ok((forward, relay))
}

/// The way to `host` changed under a window attached to it (「在新窗口打开」, then `fibo remote
/// join` or 路线): its forward at `root` starts again the new way. The new one is ready to
/// listen before the old one goes, and takes its place in one step, so the window never
/// finds `root` unattached and starts a host of its own there; its connections reconnect.
pub fn restart(host: &str, root: &Path) -> io::Result<()> {
    let attempt = Attempt::default();
    let (forward, relay) = prepare(host, root.join("workbench.sock"), &attempt)?;
    if let Some(old) = take_place(&forward) {
        stop_forward(&old);
    }
    launch(&forward, root, relay)?;
    ensure_forward(&forward, &attempt)
}

/// Puts `forward` where the one at its socket is, in one step, and returns that one stopped.
fn take_place(forward: &Arc<Forward>) -> Option<Arc<Forward>> {
    let mut forwards = crate::sync::lock(&FORWARDS);
    let old = (forwards.iter().position(|f| f.local == forward.local)).map(|i| forwards.remove(i));
    if let Some(old) = &old {
        old.stopped.store(true, Ordering::Release);
    }
    forwards.push(forward.clone());
    old
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The new way takes the old one's place at once: the window's socket is never left
    /// unattached (where it would start a host of its own), and the old forward's
    /// connections are told it was replaced, so they reconnect through the new one.
    #[test]
    fn a_new_way_takes_the_old_ones_place_in_one_step() {
        let root = std::env::temp_dir().join(format!("fibo-restart-{}", std::process::id()));
        let socket = root.join("workbench.sock");
        let old = Arc::new(Forward::new(
            Spec::new("mac2".into()),
            socket.clone(),
            false,
        ));
        crate::sync::lock(&FORWARDS).push(old.clone());
        let mut relay = Spec::new("mac2".into());
        relay.via = Via::Relay;
        let new = Arc::new(Forward::new(relay, socket, false));
        let replaced = take_place(&new).expect("the old forward");
        assert!(Arc::ptr_eq(&replaced, &old));
        assert!(old.stopped.load(Ordering::Acquire));
        let found = Host::of(&root).0.expect("still attached");
        assert!(Arc::ptr_eq(&found, &new));
        assert_eq!(found.spec.via, Via::Relay);
        assert!(matches!(
            Host(Some(old)).workspace_connection(&Attempt::default()),
            Err(e) if e.kind() == io::ErrorKind::Interrupted
        ));
        crate::sync::lock(&FORWARDS).retain(|f| !Arc::ptr_eq(f, &new));
        assert!(!root.exists(), "nothing started");
    }
}
