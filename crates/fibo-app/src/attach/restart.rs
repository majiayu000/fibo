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

impl Host {
    pub fn same_forward(&self, other: &Self) -> bool {
        matches!((&self.0, &other.0), (Some(a), Some(b)) if Arc::ptr_eq(a, b))
    }

    /// A standalone window follows a change of route or pairing for its machine.
    pub fn restart(&mut self) -> io::Result<()> {
        let current = self
            .0
            .as_ref()
            .ok_or_else(|| io::Error::other("not attached"))?;
        let attempt = Attempt::default();
        let (forward, relay) = prepare(&current.spec.host, current.local.clone(), &attempt)?;
        let root = forward
            .local
            .parent()
            .ok_or_else(|| io::Error::other("no forward directory"))?;
        self.replace_forward(&forward)?;
        launch(&forward, root, relay)?;
        ensure_forward(&forward, &attempt)
    }

    /// Keep the window on the same source as the registered socket, even if the new
    /// supervisor takes longer than the initial wait to connect.
    pub(super) fn replace_forward(&mut self, forward: &Arc<Forward>) -> io::Result<()> {
        same_machine(self.machine(), forward)?;
        if let Some(old) = take_place(forward) {
            stop_forward(&old);
        }
        self.0 = Some(forward.clone());
        Ok(())
    }
}

/// The window shows one machine's work, and what it asked for may still be sent again on the
/// same socket: a name that now leads to another machine keeps the old way, and so does one
/// whose machine gives no id to compare.
fn same_machine(shown: Option<(String, String)>, forward: &Forward) -> io::Result<()> {
    let shown = shown.map(|(id, _)| id).unwrap_or_default();
    let now = (forward.info().as_ref()).is_some_and(|i| !shown.is_empty() && i.machine.0 == shown);
    now.then_some(())
        .ok_or_else(|| io::Error::other("not known to be the machine this window shows"))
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

    /// A name joined again can lead to another machine: this window must not go there.
    #[test]
    fn only_the_same_machine_takes_the_windows_socket() {
        let to = |id: &str| {
            let forward = Forward::new(Spec::new("mac2".into()), "/tmp/w.sock".into(), false);
            let answer = (id.to_owned(), "mac2".to_owned());
            (forward.learn(
                Via::Ssh,
                (String::new(), String::new(), String::new(), answer, None),
            ))
            .unwrap();
            forward
        };
        let shown = |id: &str| Some((id.to_owned(), "mac2".to_owned()));
        assert!(same_machine(shown("a"), &to("a")).is_ok());
        assert!(same_machine(shown("a"), &to("b")).is_err());
        assert!(same_machine(shown(""), &to("")).is_err());
        assert!(same_machine(None, &to("a")).is_err());
    }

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
