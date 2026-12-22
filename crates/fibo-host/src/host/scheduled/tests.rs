//! The clock, the account and the terminal are held by the test; the store is a real one, so
//! a restart reads back what the host before it wrote.
use super::super::tests::test_host;
use super::*;
use fibo_core::content::{Content, Turn};
use fibo_core::quota::{Quota, Window};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;

const DUE: u64 = 2_000_000;

pub(super) struct Fake {
    pub now: Cell<u64>,
    /// Used percent and when it renews; None: cannot be read.
    used: Cell<Option<(u16, u64)>>,
    reads: Cell<u32>,
    hold: Cell<Option<Hold>>,
    pub sent: RefCell<Vec<(String, u64)>>,
    pub fails: RefCell<Option<io::Error>>,
    /// What the user does while the account is being asked.
    meanwhile: RefCell<Option<Box<dyn Fn()>>>,
}
impl Fake {
    pub fn at(now: u64) -> Self {
        Self {
            now: Cell::new(now),
            used: Cell::new(Some((3, now + 9_000))),
            reads: Cell::new(0),
            hold: Cell::new(None),
            sent: Default::default(),
            fails: Default::default(),
            meanwhile: Default::default(),
        }
    }
    pub fn sent(&self) -> Vec<String> {
        self.sent.borrow().iter().map(|(t, _)| t.clone()).collect()
    }
}
impl World for Fake {
    fn now(&self) -> u64 {
        self.now.get()
    }
    fn read(&self, _: &Account) -> io::Result<Reading> {
        self.reads.set(self.reads.get() + 1);
        if let Some(act) = &*self.meanwhile.borrow() {
            act();
        }
        let (used, resets_at) = (self.used.get()).ok_or_else(|| io::Error::other("offline"))?;
        Ok(Reading {
            quota: Quota {
                at: self.now(),
                windows: vec![Window {
                    minutes: 10_080,
                    used,
                    resets_at,
                    name: String::new(),
                }],
                ..Default::default()
            },
            allowed: None,
        })
    }
    fn hold(&self, _: &Host, _: &str) -> Option<Hold> {
        self.hold.get()
    }
    fn send(&self, shared: &Shared, terminal: &str, _: &ControlTarget) -> io::Result<()> {
        // What a crash right now would leave behind.
        let stored = lock(shared)?.workspace.scheduled.clone().unwrap();
        assert!(stored
            .values()
            .any(|e| matches!(e.step, Step::Acting { .. })));
        assert!(lock(shared)?.typing_for_someone(), "a handover must wait");
        (self.sent.borrow_mut()).push((terminal.into(), self.now()));
        self.fails.borrow_mut().take().map_or(Ok(()), Err)
    }
    fn start(
        &self,
        shared: &Shared,
        task: &str,
        with: &TaskStart,
        terminal: String,
    ) -> io::Result<()> {
        assert!(lock(shared)?.typing_for_someone(), "a handover must wait");
        let said = format!("{task} {} {}", with.agent.key(), with.cwd);
        self.sent.borrow_mut().push((said, self.now()));
        if let Some(e) = self.fails.borrow_mut().take() {
            return Err(e);
        }
        // As a launch leaves it: stored with its terminal.
        let mut host = lock(shared)?;
        let mut next = host.workspace.clone();
        next.terminals.push(terminal_row(&terminal));
        host.commit(next)
    }
}
pub(in crate::host) fn terminal_row(id: &str) -> Terminal {
    Terminal {
        id: id.into(),
        space: "s".into(),
        argv: vec!["/bin/sh".into()],
        cwd: "/tmp".into(),
        pid: Some(1),
        state: ProcessState::Running,
        exit_code: None,
        error: None,
    }
}

fn content(turn: Turn, key: &str) -> Content {
    Content {
        turn,
        turn_key: key.into(),
        error: "You've hit your usage limit. Try again at 7:04 AM.".into(),
        signal_at: 1_000,
        ..Default::default()
    }
}

/// `ids` stopped by the limit in terminals of the same names, all ticked, due at `DUE`.
pub(in crate::host) fn stopped(ids: &[&str]) -> (Shared, PathBuf) {
    let root = std::env::temp_dir().join(format!("kl-sched-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let (store, empty) = Store::open(&root).unwrap();
    let index = crate::log_index::Index::open(&root, vec![]).unwrap();
    let mut host = test_host(&root, store, empty, index);
    let mut next = host.workspace.clone();
    next.spaces.push(Space {
        id: "s".into(),
        name: "s".into(),
        cwd: "/tmp".into(),
    });
    for id in ids {
        next.terminals.push(terminal_row(id));
        let s = super::super::tests::session(id, 1_000, Some(id), true);
        next.agent_sessions.push(s.into());
        let c = content(Turn::Error, "k1");
        next.content.insert((*id).to_string(), c.into());
        let entry = Scheduled {
            work: Work::Continue {
                session: (*id).into(),
                terminal: (*id).into(),
                turn: "k1".into(),
            },
            armed: 1_500,
            due: DUE,
            step: Step::Waiting {
                hold: None,
                again: 0,
                tried: None,
            },
        };
        next.scheduled
            .get_or_insert_default()
            .insert((*id).into(), entry);
    }
    host.commit(next).unwrap();
    (Arc::new(Mutex::new(host)), root)
}

/// The host goes away and another opens the same directory. `kept`: handed over alive.
pub(super) fn restart(shared: Shared, root: &Path, kept: &[&str]) -> Shared {
    let content = lock(&shared).unwrap().workspace.content.clone();
    drop(shared);
    let kept: HashSet<String> = kept.iter().map(|k| k.to_string()).collect();
    let (store, mut workspace) = Store::open_keeping(root, &kept).unwrap();
    // The index reads the logs again; nothing in them changed.
    workspace.content = content;
    let index = crate::log_index::Index::open(root, vec![]).unwrap();
    Arc::new(Mutex::new(test_host(root, store, workspace, index)))
}

/// The end of a test: the store is closed first, for Windows deletes no file still open.
pub(in crate::host) fn gone(shared: Shared, root: PathBuf) {
    drop(shared);
    fs::remove_dir_all(root).unwrap();
}

pub(super) fn step(shared: &Shared, id: &str) -> Step {
    let host = lock(shared).unwrap();
    host.workspace.scheduled_for(id).unwrap().step.clone()
}
fn change(shared: &Shared, id: &str, turn: Turn, key: &str) {
    let mut host = lock(shared).unwrap();
    let c = content(turn, key);
    host.workspace.content.insert(id.into(), c.into());
}
pub(super) fn dropped(shared: &Shared, id: &str) -> Option<Dropped> {
    match step(shared, id) {
        Step::Dropped { why, .. } => Some(why),
        _ => None,
    }
}
fn held(shared: &Shared, id: &str) -> Option<Hold> {
    match step(shared, id) {
        Step::Waiting { hold, .. } => hold,
        other => panic!("{other:?}"),
    }
}

#[test]
fn it_goes_out_once_after_the_moment_and_only_with_the_limit_open() {
    let (shared, root) = stopped(&["a"]);
    let w = Fake::at(DUE - 1);
    assert_eq!(pass(&shared, &w).unwrap(), Some(DUE));
    assert_eq!(
        (w.reads.get(), w.sent().len()),
        (0, 0),
        "not before it is due"
    );

    // The clock alone sends nothing: the account says it is still used up.
    w.now.set(DUE);
    w.used.set(Some((100, DUE + 500)));
    pass(&shared, &w).unwrap();
    assert_eq!(held(&shared, "a"), Some(Hold::Spent(Some(DUE + 500))));
    assert!(w.sent().is_empty());
    // Not asked again until it says it renews.
    w.now.set(DUE + 499);
    pass(&shared, &w).unwrap();
    assert_eq!(w.reads.get(), 1);

    w.now.set(DUE + 560);
    w.used.set(Some((0, DUE + 90_000)));
    assert_eq!(pass(&shared, &w).unwrap(), None, "nothing waits any more");
    assert_eq!(w.sent(), ["a"]);
    assert_eq!(step(&shared, "a"), Step::Done { at: DUE + 560 });
    for later in [1, 100, 100_000] {
        w.now.set(DUE + 560 + later);
        pass(&shared, &w).unwrap();
    }
    assert_eq!(w.sent(), ["a"], "never a second time");
    gone(shared, root);
}

#[test]
fn a_new_host_carries_on_and_never_repeats() {
    let (shared, root) = stopped(&["a", "b"]);
    let w = Fake::at(DUE - 10);
    pass(&shared, &w).unwrap();
    // Handed over before the moment: the next host sends it.
    let shared = restart(shared, &root, &["a", "b"]);
    w.now.set(DUE);
    pass(&shared, &w).unwrap();
    assert_eq!(w.sent(), ["a"]);
    // Handed over between the two: the first is not repeated, the second still waits its turn.
    let shared = restart(shared, &root, &["a", "b"]);
    w.now.set(DUE + 30);
    pass(&shared, &w).unwrap();
    assert_eq!(w.sent(), ["a"]);
    w.now.set(DUE + APART);
    pass(&shared, &w).unwrap();
    assert_eq!(w.sent(), ["a", "b"]);
    gone(shared, root);
}

#[test]
fn a_crash_while_typing_is_unsure_and_a_lost_terminal_is_said() {
    let (shared, root) = stopped(&["a", "b"]);
    lock(&shared)
        .unwrap()
        .set_steps([("a".to_owned(), Step::Acting { at: DUE })].into_iter())
        .unwrap();
    let shared = restart(shared, &root, &["a"]);
    let w = Fake::at(DUE + 5);
    pass(&shared, &w).unwrap();
    assert_eq!(dropped(&shared, "a"), Some(Dropped::Unsure));
    assert_eq!(dropped(&shared, "b"), Some(Dropped::Moved));
    assert!(w.sent().is_empty());
    gone(shared, root);
}

/// Asleep from before the moment until days after: due at once on waking, offline at first,
/// and the day it is given is counted from then.
#[test]
fn a_computer_that_slept_through_the_moment_still_sends_once() {
    let (shared, root) = stopped(&["a"]);
    let w = Fake::at(DUE - 100);
    pass(&shared, &w).unwrap();
    let woke = DUE + 3 * 86_400;
    w.now.set(woke);
    w.used.set(None);
    let next = pass(&shared, &w).unwrap().unwrap();
    assert!(
        next <= woke + LOOK_AGAIN,
        "a sleeping clock is never trusted for long"
    );
    assert_eq!(held(&shared, "a"), Some(Hold::Unread));
    w.now.set(woke + UNREAD_AGAIN);
    w.used.set(Some((1, woke + 90_000)));
    pass(&shared, &w).unwrap();
    assert_eq!(w.sent(), ["a"]);
    gone(shared, root);
}

#[test]
fn it_gives_up_a_day_after_the_first_try() {
    let (shared, root) = stopped(&["a"]);
    let w = Fake::at(DUE);
    w.used.set(None);
    pass(&shared, &w).unwrap();
    w.now.set(DUE + GIVE_UP - 1);
    pass(&shared, &w).unwrap();
    assert_eq!(held(&shared, "a"), Some(Hold::Unread));
    w.now.set(DUE + GIVE_UP);
    w.used.set(Some((0, DUE + 90_000)));
    assert_eq!(pass(&shared, &w).unwrap(), None);
    assert_eq!(dropped(&shared, "a"), Some(Dropped::GaveUp));
    assert!(w.sent().is_empty());
    gone(shared, root);
}

#[test]
fn unticking_or_going_on_by_hand_stops_it_even_while_the_account_is_asked() {
    // Before the moment.
    let (shared, root) = stopped(&["a"]);
    let untick = |shared: &Shared| {
        let mut host = lock(shared).unwrap();
        let mut next = host.workspace.clone();
        next.edit(Edit::ContinueAfterQuota {
            session: "a".into(),
            turn: "k1".into(),
            on: false,
        })
        .unwrap();
        host.commit(next).unwrap();
    };
    untick(&shared);
    let w = Fake::at(DUE);
    assert_eq!(pass(&shared, &w).unwrap(), None);
    assert_eq!((w.reads.get(), w.sent().len()), (0, 0));
    gone(shared, root);

    // While the answer is on its way.
    let (shared, root) = stopped(&["a"]);
    let w = Fake::at(DUE);
    let there = shared.clone();
    *w.meanwhile.borrow_mut() = Some(Box::new(move || untick(&there)));
    pass(&shared, &w).unwrap();
    assert_eq!((w.reads.get(), w.sent().len()), (1, 0));
    w.meanwhile.take();
    gone(shared, root);

    // The user continued it, then or before.
    let (shared, root) = stopped(&["a"]);
    let w = Fake::at(DUE);
    let there = shared.clone();
    *w.meanwhile.borrow_mut() = Some(Box::new(move || change(&there, "a", Turn::Running, "k2")));
    pass(&shared, &w).unwrap();
    w.meanwhile.take();
    w.now.set(DUE + 60);
    pass(&shared, &w).unwrap();
    assert!(w.sent().is_empty());
    assert_eq!(dropped(&shared, "a"), Some(Dropped::WentOn));
    gone(shared, root);
}

#[test]
fn a_prompt_or_a_half_typed_line_holds_it_and_the_card_says_so_beforehand() {
    let (shared, root) = stopped(&["a"]);
    let w = Fake::at(DUE - 1_000);
    w.hold.set(Some(Hold::Prompt));
    pass(&shared, &w).unwrap();
    assert_eq!(
        held(&shared, "a"),
        Some(Hold::Prompt),
        "said while there is time"
    );
    w.now.set(DUE);
    w.hold.set(Some(Hold::Draft));
    pass(&shared, &w).unwrap();
    assert_eq!(held(&shared, "a"), Some(Hold::Draft));
    assert_eq!(w.reads.get(), 0, "no use asking yet");
    w.now.set(DUE + 60);
    w.hold.set(None);
    pass(&shared, &w).unwrap();
    assert_eq!(w.sent(), ["a"]);
    gone(shared, root);
}

#[test]
fn conversations_on_one_account_go_one_at_a_time() {
    let (shared, root) = stopped(&["a", "b", "c"]);
    let w = Fake::at(DUE);
    pass(&shared, &w).unwrap();
    assert_eq!((w.reads.get(), w.sent()), (1, vec!["a".to_owned()]));
    assert_eq!(held(&shared, "b"), Some(Hold::Queued));
    // The first used it all up again: the others wait for the next one.
    w.now.set(DUE + APART);
    w.used.set(Some((100, DUE + 18_000)));
    pass(&shared, &w).unwrap();
    assert_eq!(w.sent().len(), 1);
    assert_eq!(held(&shared, "b"), Some(Hold::Spent(Some(DUE + 18_000))));
    w.used.set(Some((0, DUE + 36_000)));
    for t in (18_060..18_600).step_by(60) {
        w.now.set(DUE + t);
        pass(&shared, &w).unwrap();
    }
    assert_eq!(w.sent(), ["a", "b", "c"]);
    let sent = w.sent.borrow();
    assert!(sent[2].1 - sent[1].1 >= APART);
    gone(shared, root);
}

#[test]
fn only_a_send_proven_not_typed_is_tried_again() {
    let (shared, root) = stopped(&["a"]);
    let w = Fake::at(DUE);
    *w.fails.borrow_mut() = Some(not_typed(io::Error::other("a menu came up")));
    pass(&shared, &w).unwrap();
    assert_eq!(held(&shared, "a"), Some(Hold::Busy));
    assert!(!lock(&shared).unwrap().typing_for_someone());
    w.now.set(DUE + 60);
    *w.fails.borrow_mut() = Some(io::Error::other("write timed out"));
    pass(&shared, &w).unwrap();
    assert_eq!(dropped(&shared, "a"), Some(Dropped::Unsure));
    w.now.set(DUE + 9_000);
    pass(&shared, &w).unwrap();
    assert_eq!(w.sent().len(), 2);
    gone(shared, root);
}

/// A store that takes nothing: not written down, so not sent; and an outcome it refused is
/// written before anything else happens, not sent for again.
#[test]
fn what_cannot_be_written_down_is_not_sent() {
    let (shared, root) = stopped(&["a"]);
    let w = Fake::at(DUE);
    pass(&shared, &Fake::at(DUE - 5)).unwrap();
    let there = shared.clone();
    *w.meanwhile.borrow_mut() = Some(Box::new(move || {
        lock(&there).unwrap().store.refuse_next_commit()
    }));
    assert!(pass(&shared, &w).is_err());
    assert!(w.sent().is_empty());
    w.meanwhile.take();
    w.now.set(DUE + 60);
    pass(&shared, &w).unwrap();
    assert_eq!(w.sent(), ["a"]);

    let mut host = lock(&shared).unwrap();
    host.set_steps([("a".to_owned(), Step::Acting { at: DUE })].into_iter())
        .unwrap();
    let done = Step::Done { at: DUE + 60 };
    host.scheduler.unsaved.insert("a".into(), done.clone());
    host.store.refuse_next_commit();
    drop(host);
    assert!(pass(&shared, &w).is_err());
    pass(&shared, &w).unwrap();
    assert_eq!(step(&shared, "a"), done);
    assert_eq!(w.sent(), ["a"]);
    gone(shared, root);
}
