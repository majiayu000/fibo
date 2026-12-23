//! A shell a Stop has just listed, before the first look at its process says whether it is
//! a job or a server.
use super::*;

/// After a Stop, how long a shell it listed counts as a job with no look at its process
/// yet. Looks come every `shells::EVERY`; without an end, an agent whose process is never
/// found would keep its session spinning.
const FIRST_LOOK: Duration = Duration::from_secs(3 * shells::EVERY);

impl ShellWatch {
    /// Whether `session`'s last Stop listed shells a moment ago.
    pub(super) fn awaits_first_look(&self, session: &str) -> bool {
        (self.listed_at.get(session)).is_some_and(|at| at.elapsed() < FIRST_LOOK)
    }
    /// Drops the Stops whose `FIRST_LOOK` is over; true when one of them still has a shell
    /// nobody looked at, which stops counting as a job without a verdict to say so.
    pub(super) fn first_looks_over(&mut self) -> bool {
        let mut unseen = false;
        let (commands, judged) = (&self.commands, &self.judged);
        self.listed_at.retain(|session, at| {
            let waits = at.elapsed() < FIRST_LOOK;
            unseen |= !waits
                && commands.get(session).is_some_and(|tasks| {
                    (tasks.iter()).any(|(t, _)| !judged.contains_key(&(session.clone(), t.clone())))
                });
            waits
        });
        unseen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 166 times in six days a Stop with a job left read 等你验收 for up to five seconds,
    /// long enough for its banner, until the first look put it back to 在跑 (12-23).
    #[test]
    fn a_shell_a_stop_just_listed_is_a_job_until_its_first_look() {
        let facts = |ids: &[&str]| HookFacts {
            background: Some(Background {
                shells: ids.len() as u32,
                ..Default::default()
            }),
            shells: ids
                .iter()
                .map(|id| fibo_core::protocol::HookShell {
                    id: (*id).into(),
                    command: "cargo test".into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        // Long after the host started: only the Stop itself holds the state.
        let mut watch = ShellWatch {
            started: Instant::now().checked_sub(SETTLE + Duration::from_secs(1)),
            ..Default::default()
        };
        watch.listed("s", &facts(&["b1"]));
        assert!(watch.job("s", "b1"), "not looked at yet");
        assert!(!watch.first_looks_over());
        assert!(!watch.job("other", "b1"));

        // A server's verdict wins at once.
        let targets = vec![("s".to_owned(), 1, watch.commands["s"].clone())];
        let server = shells::Seen {
            listening: true,
            own_client: false,
            worker: false,
            age: 60,
            port: None,
            ephemeral: None,
        };
        let seen = HashMap::from([("b1".to_owned(), server)]);
        assert!(watch.judge(&targets, &Workspace::default(), &seen));
        assert!(!watch.job("s", "b1"));

        // Never looked at: it stops counting, and clients are told once.
        watch.listed("s", &facts(&["b2"]));
        let long_ago = Instant::now().checked_sub(FIRST_LOOK).unwrap();
        watch.listed_at.insert("s".into(), long_ago);
        assert!(!watch.job("s", "b2"));
        assert!(watch.first_looks_over());
        assert!(!watch.first_looks_over());
        // The next Stop left nothing.
        watch.listed("s", &facts(&["b3"]));
        watch.listed("s", &facts(&[]));
        assert!(watch.listed_at.is_empty());
    }
}
