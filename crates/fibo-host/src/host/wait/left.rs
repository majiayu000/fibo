//! A prompt can leave with nobody answering it: Claude Code turns an approval down by itself
//! after two minutes and works on. An answer clears the wait as it is typed; here nothing is
//! typed, and the working line that comes back ticks faster than a screen counts as quiet.
use super::*;

impl Host {
    /// Whether the prompt last read on this terminal gave way to a running turn, from the
    /// once-a-second sample of a busy screen. The working line has to be there: a frame
    /// caught half drawn lacks the prompt too, and ending the wait on one would ask twice.
    pub(in crate::host) fn prompt_left(&self, terminal: &str, tail: &str) -> bool {
        self.screen_waits.get(terminal).is_some_and(|e| e.waiting())
            && self.workspace.current_agent(terminal).is_some_and(|s| {
                crate::agents::adapter(s.runtime).screen_busy(tail) == Some(true)
                    && !crate::screen_rules::explain(crate::screen_rules::rules(s.runtime), tail)
                        .waiting()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::tests::{fixture, session};
    use crate::screen_rules::{bundled, explain};

    #[test]
    fn only_a_working_line_without_the_prompt_ends_it() {
        for (agent, prompt, working) in [
            (
                Agent::Claude,
                "Bash command\n  git push\nDo you want to proceed?\n❯ 1. Yes\n  2. No\n",
                "✻ Dilly-dallying… (2m 29s · ↓ 10.5k tokens)\n",
            ),
            (
                Agent::Codex,
                "Would you like to run the following command?\n$ git push\n› 1. Yes, proceed (y)\n  2. No (esc)\n",
                "• Working (12s • esc to interrupt)\n",
            ),
        ] {
            let (mut host, root) = fixture();
            let mut live = session("live", 0, Some("t"), true);
            live.runtime = agent;
            host.workspace.agent_sessions = vec![live.into()];
            assert!(!host.prompt_left("t", working), "{agent:?}: nothing asked");
            let seen = explain(bundled(agent), prompt);
            assert!(seen.waiting(), "{agent:?}: the fixture asks");
            host.screen_waits.insert("t".into(), seen);
            assert!(!host.prompt_left("t", prompt), "{agent:?}: still asked");
            let both = format!("{working}{prompt}");
            assert!(!host.prompt_left("t", &both), "{agent:?}: asked mid-turn");
            for half_drawn in ["", "\n \n", "Bash command\n  git push\n"] {
                assert!(!host.prompt_left("t", half_drawn), "{agent:?}: half drawn");
            }
            assert!(host.prompt_left("t", working), "{agent:?}: gone");
            assert!(!host.prompt_left("another", working));
            drop(host);
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}
