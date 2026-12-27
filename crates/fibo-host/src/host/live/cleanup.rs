//! Releases per-terminal in-memory runtime maps once a terminal exits or is closed.
use super::*;

/// Drops transient runtime state keyed by `id` and prunes expired or inactive `reconciled`
/// entries. Returns whether any field on `host.recognition` changed.
pub(super) fn clear_terminal_runtime(host: &mut Host, id: &str) -> bool {
    host.terminal_tokens.remove(id);
    host.screen_waits.remove(id);
    host.waits.remove(id);
    host.screen_answered.remove(id);
    host.http_asks.remove(id);
    host.title_busy.remove(id);
    host.screen_busy.remove(id);
    host.submits.remove(id);
    host.input_probes.remove(id);

    let now = Instant::now();
    host.reconciled.retain(|sid, at| {
        now < *at + RECONCILE_EVERY
            && host
                .workspace
                .agent_sessions
                .iter()
                .any(|s| s.current && s.id == *sid)
    });

    let mut changed = false;
    changed |= host.recognition.terminal_titles.remove(id).is_some();
    changed |= host.recognition.terminal_commands.remove(id).is_some();
    changed |= host.clear_launch_notice(id);
    changed |= host.recognition.terminal_reports.remove(id).is_some();
    changed |= host.recognition.terminal_trust.remove(id).is_some();
    changed |= host.recognition.terminal_update.remove(id).is_some();
    changed |= host.recognition.terminal_hooks.remove(id).is_some();
    changed |= host.recognition.terminal_modes.remove(id).is_some();
    changed |= host.recognition.terminal_hints.remove(id).is_some();
    changed |= host.recognition.terminal_notes.remove(id).is_some();
    changed |= host.recognition.terminal_agents.remove(id).is_some();
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[test]
    fn exiting_a_terminal_clears_all_transient_runtime_maps() {
        let (mut host, root) = crate::host::tests::fixture();
        let tid = "t-gone";
        host.terminal_tokens.insert(tid.into(), "tok".into());
        host.screen_waits.insert(
            tid.into(),
            crate::screen_rules::explain(crate::screen_rules::default_rules(), "$ "),
        );
        host.screen_answered.insert(tid.into(), Instant::now());
        host.title_busy
            .insert(tid.into(), BusyCue::new("s-old", 1, None));
        host.screen_busy
            .insert(tid.into(), BusyCue::new("s-old", 1, None));
        host.submits.insert(tid.into(), VecDeque::from([100]));
        host.input_probes.insert(tid.into());
        host.reconciled.insert("s-old".into(), Instant::now());
        host.recognition
            .terminal_titles
            .insert(tid.into(), "vim".into());
        host.recognition.terminal_commands.insert(
            tid.into(),
            LastCommand {
                exit: Some(0),
                took_ms: 12,
            },
        );
        host.recognition
            .terminal_agents
            .insert(tid.into(), Agent::Claude);
        host.recognition.terminal_launches.insert(
            tid.into(),
            fibo_core::model::EndedStart {
                start: fibo_core::model::AgentStart::new(Agent::Claude, None),
                exit: None,
                server_shutting_down: false,
                at: 1,
            },
        );

        assert!(clear_terminal_runtime(&mut host, tid));
        assert!(host.terminal_tokens.is_empty());
        assert!(host.recognition.terminal_launches.is_empty());
        assert!(host.screen_waits.is_empty());
        assert!(host.screen_answered.is_empty());
        assert!(host.http_asks.is_empty());
        assert!(host.title_busy.is_empty());
        assert!(host.screen_busy.is_empty());
        assert!(host.submits.is_empty());
        assert!(host.input_probes.is_empty());
        assert!(host.reconciled.is_empty());
        assert!(host.recognition.terminal_titles.is_empty());
        assert!(host.recognition.terminal_commands.is_empty());
        assert!(host.recognition.terminal_agents.is_empty());

        drop(host);
        let _ = fs::remove_dir_all(root);
    }
}
