//! A plan menu the screen rules take for an approval. Claude 2.1.340 reworded its menu and
//! the approval rule took it: 允许 pressed 「Yes, and use auto mode」 (4b47c4e6). The next
//! rewording is not in the rules either, but the log or a hook names the call: ExitPlanMode.
use super::*;
use crate::screen_rules::Explained;

pub(super) fn refused() -> io::Error {
    io::Error::other(t!(
        "日志说它在等你确认计划，画面却像审批，没有按键；请到终端里看清楚再选"
    ))
}

impl Host {
    /// From the stored card, not a snapshot: only the plan's own result ends it there. With
    /// no log, or one not read yet, the screen decides alone.
    pub(in crate::host) fn plan_read_as_approval(&self, terminal: &str, seen: &Explained) -> bool {
        seen.approval().is_some() && self.logged_plan(terminal).is_some()
    }

    fn logged_plan(&self, terminal: &str) -> Option<&Content> {
        let s = self.workspace.current_agent(terminal)?;
        let c = self.workspace.content.get(&s.id)?;
        crate::content::waits_on_plan(c).then_some(c)
    }

    /// No surface offers an answer: the card says it is a plan, and the terminal shows it.
    pub(in crate::host) fn withdraw_plan_approval(
        &self,
        terminal: &str,
        seen: &Explained,
        c: &mut Content,
    ) {
        if seen.approval().is_none() {
            return;
        }
        if let Some(log) = self.logged_plan(terminal) {
            crate::content::show_logged_plan(c, log);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::terminal;
    use super::*;
    use crate::content::Parser;
    use fibo_core::content::Source;
    use serde_json::{json, Value};

    /// 2.1.340's real menu with its third option reworded once more: no plan rule knows it.
    fn reworded() -> String {
        let screen =
            include_str!("../../../tests/fixtures/screens/claude/plan-ready-to-code-real.txt");
        let next = screen.replace("Tell Claude what to change", "Refine this plan");
        assert_ne!(next, screen);
        next.trim_end().to_owned()
    }
    const BASH: &str = "Bash command\n\n  touch b.txt\n  Create b.txt\n\nDo you want to proceed?\n❯ 1. Yes\n  2. Yes, and don't ask again for touch commands\n  3. No";

    fn log(p: &mut Parser, block: Value) {
        let kind = if block["type"] == "tool_result" {
            "user"
        } else {
            "assistant"
        };
        let row = json!({"type": kind, "message": {"content": [block]}});
        p.add(Agent::Claude, row.to_string().as_bytes(), Source::default());
    }

    struct Fixture {
        shared: Shared,
        child: term::Child,
        root: std::path::PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            // A plain reader: an interactive shell still starting up may not own the input yet.
            let argv = vec![
                fibo_platform::shell::sh().to_string_lossy().into_owned(),
                "-c".into(),
                ": > ready; read -r end".into(),
            ];
            let (mut host, child, root) = terminal(&argv, Agent::Claude, "");
            let until = Instant::now() + Duration::from_secs(15);
            while !root.join("ready").exists() {
                assert!(Instant::now() < until, "input reader did not start");
                std::thread::sleep(Duration::from_millis(10));
            }
            host.workspace.terminals.push(Terminal {
                id: "t".into(),
                space: "s".into(),
                argv,
                cwd: root.to_string_lossy().into_owned(),
                pid: Some(child.id()),
                state: ProcessState::Running,
                exit_code: None,
                error: None,
            });
            let shared = Arc::new(Mutex::new(host));
            Self {
                shared,
                child,
                root,
            }
        }
        fn show(&self, text: &str) {
            let mut host = lock(&self.shared).unwrap();
            let live = Arc::clone(&host.terminals["t"]);
            let mut live = lock(&live).unwrap();
            live.vt.feed(b"\x1b[3J\x1b[2J\x1b[H");
            live.vt.feed(text.replace('\n', "\r\n").as_bytes());
            let tail = live.vt.tail_text(usize::from(live.rows)).unwrap();
            let rules = crate::screen_rules::rules(Agent::Claude);
            let mut seen = crate::screen_rules::explain(rules, &tail);
            assert!(seen.approval().is_some(), "the approval rule takes it");
            bind_context(&mut seen, &live.vt.tail_text(400).unwrap()).unwrap();
            drop(live);
            host.set_screen_wait("t", Some(seen)).unwrap();
        }
        fn read(&self, p: &Parser) {
            let mut host = lock(&self.shared).unwrap();
            host.workspace
                .content
                .insert("s1".into(), Arc::new(p.card.clone()));
        }
        fn card(&self) -> (Arc<Content>, fibo_remote::protocol::Card) {
            let host = lock(&self.shared).unwrap();
            let w = host.snapshot();
            let now = fibo_core::content::now();
            let card = fibo_core::remote_cards::cards(&w, &host.recognition, now)
                .into_iter()
                .find(|c| c.id == "t")
                .unwrap();
            (Arc::clone(&w.content["s1"]), card)
        }
        fn answer(&self, instance: Option<String>, allow: bool, always: bool) -> io::Result<()> {
            let target = lock(&self.shared).unwrap().approval_target("t");
            let question = if lock(&self.shared).unwrap().screen_waits["t"].approval()
                == Some("Do you want to proceed?")
            {
                "Do you want to proceed?"
            } else {
                "Would you like to proceed?"
            };
            let answer = ApprovalAnswer {
                id: "t".into(),
                target: target.filter(|_| instance.is_some()),
                question: question.into(),
                allow,
                always,
                ..Default::default()
            };
            answer_instance(&self.shared, answer, instance)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = self.child.kill();
            // Its exit waits for the echo nobody reads, until the terminal is closed.
            if let Ok(mut host) = lock(&self.shared) {
                host.terminals.clear();
            }
            let _ = self.child.wait();
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn a_plan_the_rules_take_for_an_approval_offers_and_takes_no_answer() {
        let f = Fixture::new();
        // No log yet: as before, the screen alone decides.
        f.read(&Parser::default());
        f.show(&reworded());
        let (c, card) = f.card();
        assert_eq!(c.approval, "Would you like to proceed?");
        let before = card.wait_instance.expect("offered while no log says more");

        let mut p = Parser::default();
        log(
            &mut p,
            json!({"type": "tool_use", "id": "exit", "name": "ExitPlanMode", "input": {"plan": "Add plan-ok"}}),
        );
        f.read(&p);
        let (c, card) = f.card();
        // The peek bar, the phone's card, the notifications and `fibo events` read these.
        assert_eq!(c.approval, "");
        assert!(!c.permission_prompt);
        assert_eq!(c.wait_instance, None);
        assert_eq!((card.approval, card.wait_instance), (None, None));
        assert_eq!(card.phase, fibo_remote::protocol::Phase::Waiting);
        assert!(card.waiting.unwrap().contains("Add plan-ok"));

        let written = lock(&f.shared).unwrap().terminals["t"]
            .lock()
            .unwrap()
            .input
            .observe_writes();
        let target = lock(&f.shared).unwrap().approval_target("t").unwrap();
        let refused = refused().to_string();
        assert_eq!(
            read(&f.shared, "t", &target).unwrap_err().to_string(),
            refused
        );
        for (instance, allow, always) in [
            (None, true, false),
            (None, true, true),
            (Some(before.clone()), true, false),
            (Some(before), false, false),
        ] {
            let error = f.answer(instance, allow, always).unwrap_err();
            assert_eq!(error.to_string(), refused);
        }
        assert_eq!(written.try_iter().count(), 0, "no key reached the menu");
    }

    #[test]
    fn a_command_after_the_answered_plan_can_be_allowed() {
        let f = Fixture::new();
        let mut p = Parser::default();
        log(
            &mut p,
            json!({"type": "tool_use", "id": "exit", "name": "ExitPlanMode", "input": {"plan": "Add plan-ok"}}),
        );
        f.read(&p);
        f.show(&reworded());
        assert_eq!(f.card().0.approval, "");
        log(
            &mut p,
            json!({"type": "tool_result", "tool_use_id": "exit", "content": "User has approved your plan"}),
        );
        log(
            &mut p,
            json!({"type": "tool_use", "id": "bash", "name": "Bash", "input": {"command": "touch b.txt"}}),
        );
        f.read(&p);
        f.show(BASH);
        let (c, card) = f.card();
        assert_eq!(c.approval, "Do you want to proceed?");
        let written = lock(&f.shared).unwrap().terminals["t"]
            .lock()
            .unwrap()
            .input
            .observe_writes();
        f.answer(card.wait_instance, true, false).unwrap();
        assert_eq!(written.try_iter().collect::<Vec<_>>(), [b"\r"]);
    }
}
