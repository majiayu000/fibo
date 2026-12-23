//! The clock and the wall socket are held by the test; nothing here asks the real system.
use super::super::tests::{fixture, session};
use super::*;
use fibo_core::awake::{Kept, WAIT_FOR};
use fibo_core::content::{Content, Turn};
use std::cell::Cell;
use std::rc::Rc;

const NOW: u64 = 10 * 86_400;

#[derive(Default)]
struct Fake {
    plugged: Cell<bool>,
    /// How many are held at this moment, and the most there ever were.
    held: Rc<Cell<(u32, u32)>>,
    renewed: Cell<u32>,
    lease_over: Cell<bool>,
}
struct Token(Rc<Cell<(u32, u32)>>);
impl Drop for Token {
    fn drop(&mut self) {
        let (now, most) = self.0.get();
        self.0.set((now - 1, most));
    }
}
impl Machine for Fake {
    type Held = Token;
    fn external_power(&self) -> bool {
        self.plugged.get()
    }
    fn hold(&self) -> io::Result<Token> {
        let (now, most) = self.held.get();
        self.held.set((now + 1, most.max(now + 1)));
        Ok(Token(Rc::clone(&self.held)))
    }
    fn renew(&self, _: &Token) -> io::Result<()> {
        if self.lease_over.take() {
            return Err(io::Error::other("lease over"));
        }
        self.renewed.set(self.renewed.get() + 1);
        Ok(())
    }
}

#[test]
fn it_holds_one_only_while_switched_on_plugged_in_and_waited_for() {
    let (mut host, root) = fixture();
    let w = &mut host.workspace;
    w.terminals.push(Terminal {
        id: "t".into(),
        space: "s".into(),
        argv: vec![],
        cwd: "/tmp".into(),
        pid: None,
        state: ProcessState::Running,
        exit_code: None,
        error: None,
    });
    w.tabs.push(Tab {
        id: "tab".into(),
        space: "s".into(),
        default_task: None,
        title: String::new(),
        layout: Some(fibo_core::layout::Layout::Leaf("t".into())),
    });
    w.agent_sessions
        .push(session("a", NOW, Some("t"), true).into());
    let turn = |host: &mut Host, turn| {
        let card = Content {
            turn,
            updated: NOW,
            turn_started: NOW,
            interactive: true,
            asks: vec![Default::default()],
            ..Default::default()
        };
        (host.workspace.content).insert("a".into(), Arc::new(card));
    };
    turn(&mut host, Turn::Completed);
    let shared: Shared = Arc::new(Mutex::new(host));
    let mut watch = Watch::new(Fake::default());
    let held = Rc::clone(&watch.machine.held);
    let on = |on| lock(&shared).unwrap().workspace.settings.keep_awake = on;
    let says = || {
        let host = lock(&shared).unwrap();
        host.recognition.keep_awake.clone().unwrap().held
    };

    watch.machine.plugged.set(true);
    assert!(!watch.look(&shared, NOW).unwrap(), "off, it sleeps");
    assert_eq!((held.get().0, says()), (0, None));

    on(true);
    assert!(watch.look(&shared, NOW).unwrap());
    let kept = Kept {
        waiting: 1,
        scheduled: 0,
        until: NOW + WAIT_FOR,
    };
    assert_eq!((held.get().0, says()), (1, Some(kept.clone())));
    watch.look(&shared, NOW + 60).unwrap();
    assert_eq!((held.get().0, watch.machine.renewed.get()), (1, 1));
    watch.machine.lease_over.set(true);
    watch.look(&shared, NOW + 120).unwrap();
    assert_eq!(held.get().0, 1, "a lease that ran out is taken again");

    watch.machine.plugged.set(false);
    assert!(watch.look(&shared, NOW + 180).unwrap(), "plugged in later");
    assert_eq!((held.get().0, says()), (0, None));
    watch.machine.plugged.set(true);
    watch.look(&shared, NOW + 240).unwrap();
    assert_eq!((held.get().0, says()), (1, Some(kept)));

    turn(&mut lock(&shared).unwrap(), Turn::Running);
    watch.look(&shared, NOW + 300).unwrap();
    assert_eq!((held.get().0, says()), (0, None), "you answered");
    turn(&mut lock(&shared).unwrap(), Turn::Completed);
    watch.look(&shared, NOW + 360).unwrap();
    assert_eq!(held.get().0, 1);
    on(false);
    watch.look(&shared, NOW + 420).unwrap();
    assert_eq!((held.get().0, says()), (0, None), "switched off");
    on(true);
    watch.look(&shared, NOW + 480).unwrap();
    assert_eq!(held.get().0, 1);
    assert!(!watch.look(&shared, NOW + WAIT_FOR).unwrap());
    assert_eq!((held.get().0, says()), (0, None), "forgotten");
    assert_eq!(held.get().1, 1, "never two at once");
    drop(shared);
    fs::remove_dir_all(root).unwrap();
}
