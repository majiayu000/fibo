//! The one process of a CLI in a pane, for asking that CLI about the pane's conversation
//! before any evidence has named the process: a bare `claude` names no conversation on its
//! command line, and a host that just took over has not yet asked which one it runs.
use fibo_core::model::Agent;
use fibo_platform::inspect;

/// The pid running `runtime` below `shell`, when exactly one does. A wrapper and the CLI it
/// starts count as one, the innermost kept, as `only_cli_of_screen_bound` counts them.
pub fn pane_cli(shell: u32, runtime: Agent) -> Option<u32> {
    let below = inspect::descendants(&[shell]).ok()?;
    let clis: Vec<(u32, u32)> = below
        .into_iter()
        .filter(|(pid, _)| {
            crate::agents::from_argv(&inspect::argv(*pid).unwrap_or_default()) == Some(runtime)
        })
        .collect();
    innermost_only(&clis)
}

/// Of `(pid, parent)` pairs, the one with no child among them, if it is the only such one.
fn innermost_only(clis: &[(u32, u32)]) -> Option<u32> {
    let mut inner = clis
        .iter()
        .filter(|(pid, _)| !clis.iter().any(|(_, parent)| parent == pid));
    match (inner.next(), inner.next()) {
        (Some((pid, _)), None) => Some(*pid),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_cli_or_a_wrapper_around_it_is_named_two_are_not() {
        assert_eq!(innermost_only(&[]), None);
        assert_eq!(innermost_only(&[(10, 1)]), Some(10));
        // A wrapper that starts the CLI: the CLI itself.
        assert_eq!(innermost_only(&[(10, 1), (11, 10)]), Some(11));
        // Two side by side, like a nested `claude -p` run from a shell tool: unknown.
        assert_eq!(innermost_only(&[(10, 1), (12, 1)]), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_pane_without_the_cli_names_nothing() {
        assert_eq!(pane_cli(std::process::id(), Agent::Claude), None);
    }
}
