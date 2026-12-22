//! Sends one line to a conversation once what the user ticked for it comes true
//! (docs/decisions/2026-12-22-scheduled-sends.md). The one place the host types on its own
//! for a user who is not there, so every step is written down before it is taken:
//!
//! - what waits is stored (`Workspace::scheduled`), so a restart, a handover to a newer host
//!   and a sleeping computer lose nothing;
//! - `Acting` is stored before the first byte is typed. Found again after a crash it is
//!   never sent again, only reported as unsure;
//! - the account is asked first, and again for each conversation on it, one at a time;
//! - the conversation, its turn, the screen and the input box are checked under the locks
//!   that write them.
//!
//! The thread sleeps while nothing waits.
mod start;
#[cfg(test)]
mod start_tests;
#[cfg(test)]
pub(super) mod tests;

use super::*;
use crate::agents::{adapter, composer, limits::Reading, Composer};
use fibo_core::model::{TaskStart, ON_TIME};
use fibo_core::quota_limit::{self, Room};
use std::path::PathBuf;
use std::sync::mpsc::RecvTimeoutError;

/// A sleeping computer does not count a timeout down, so no wait is longer than this.
const LOOK_AGAIN: u64 = 60;
/// Between two conversations on one account: the first shows up in the limits by then.
const APART: u64 = 90;
/// Until the next try after a reading that failed (offline right after waking) ...
const UNREAD_AGAIN: u64 = 5 * 60;
/// ... and after one that says used up without saying until when.
const SPENT_AGAIN: u64 = 10 * 60;
/// From when it was first due and looked at.
const GIVE_UP: u64 = 86_400;
/// After the user last typed there, their Enter may not have reached the log yet.
const TYPED_LATELY: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct Scheduler {
    wake: Option<SyncSender<()>>,
    /// Something is being typed: a handover waits for its outcome.
    sending: bool,
    /// Outcomes the store refused to take, to be written before anything else is done.
    unsaved: HashMap<String, Step>,
}

impl Scheduler {
    /// Called on every commit; nothing waiting costs nothing.
    pub(super) fn poke(&self, w: &Workspace) {
        if !w.scheduled.iter().flatten().any(|(_, e)| e.waiting()) {
            return;
        }
        if let Some(tx) = &self.wake {
            let _ = tx.try_send(());
        }
    }
}

/// Whose limits a conversation counts against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Account {
    agent: Agent,
    /// The CLI's own directory when it is not the default one.
    home: Option<PathBuf>,
}

/// What the scheduler does outside the host, so a test can hold the clock and the answers.
trait World {
    fn now(&self) -> u64;
    fn read(&self, account: &Account) -> io::Result<Reading>;
    /// Why the terminal cannot take a message now; None when it can.
    fn hold(&self, host: &Host, terminal: &str) -> Option<Hold>;
    fn send(&self, shared: &Shared, terminal: &str, target: &ControlTarget) -> io::Result<()>;
    /// Starts a todo in `terminal`. An error means nothing was left running.
    fn start(
        &self,
        shared: &Shared,
        task: &str,
        with: &TaskStart,
        terminal: String,
    ) -> io::Result<()>;
}

struct Real;
impl World for Real {
    fn now(&self) -> u64 {
        fibo_core::time::now()
    }
    fn read(&self, account: &Account) -> io::Result<Reading> {
        let limits = adapter(account.agent)
            .limits()
            .ok_or_else(|| io::Error::other("no limits to ask it for"))?;
        (limits.read)(account.home.as_deref(), self.now())
    }
    fn hold(&self, host: &Host, terminal: &str) -> Option<Hold> {
        screen_hold(host, terminal)
    }
    fn send(&self, shared: &Shared, terminal: &str, target: &ControlTarget) -> io::Result<()> {
        send_scheduled(shared, terminal, t!("继续"), target)
    }
    fn start(
        &self,
        shared: &Shared,
        task: &str,
        with: &TaskStart,
        terminal: String,
    ) -> io::Result<()> {
        start::start(shared, task, with, terminal)
    }
}

pub(super) fn start(shared: &Shared) -> io::Result<()> {
    let (tx, rx) = sync_channel(1);
    {
        let mut host = lock(shared)?;
        host.scheduler.wake = Some(tx);
        host.scheduler.poke(&host.workspace);
    }
    let weak = Arc::downgrade(shared);
    thread::spawn(move || {
        let mut next = None;
        loop {
            let woken = match next {
                Some(at) => {
                    let wait = u64::saturating_sub(at, fibo_core::time::now());
                    rx.recv_timeout(Duration::from_secs(wait.clamp(1, LOOK_AGAIN)))
                }
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            if woken == Err(RecvTimeoutError::Disconnected) {
                return;
            }
            // A burst of commits is one reason to look.
            thread::sleep(Duration::from_millis(300));
            let _ = rx.try_recv();
            let Some(shared) = weak.upgrade() else {
                return;
            };
            next = match pass(&shared, &Real) {
                Ok(next) => next,
                Err(e) => {
                    log::warn!("scheduled sends: {e}");
                    Some(fibo_core::time::now() + LOOK_AGAIN)
                }
            };
        }
    });
    Ok(())
}

/// An entry due now with nothing against it but the limit.
struct Ready {
    id: String,
    entry: Scheduled,
    account: Account,
    error: String,
}

/// One look at everything that waits. Returns when to look again; None: nothing waits.
fn pass(shared: &Shared, world: &impl World) -> io::Result<Option<u64>> {
    let now = world.now();
    let (ready, starts) = {
        let mut host = lock(shared)?;
        host.settle_unsaved()?;
        look(&mut host, world, now)?
    };
    for (id, entry) in &starts {
        begin(shared, world, id, entry)?;
    }
    let mut accounts: Vec<&Account> = vec![];
    for r in &ready {
        if !accounts.contains(&&r.account) {
            accounts.push(&r.account);
        }
    }
    for account in accounts {
        let mine: Vec<&Ready> = ready.iter().filter(|r| r.account == *account).collect();
        one_account(shared, world, account, &mine)?;
    }
    let host = lock(shared)?;
    let next = (host.workspace.scheduled.iter().flatten())
        .filter_map(|(_, e)| match e.step {
            // Waits for the user, whose answer is a commit.
            _ if e.missed() => None,
            Step::Waiting { again, .. } => Some(e.due.max(again)),
            _ => None,
        })
        .min();
    let unsaved = !host.scheduler.unsaved.is_empty();
    // While anything waits, what stands in its way can change without a commit: a menu, a
    // half-typed line, the user continuing it. The card says so within a minute.
    Ok((next.is_some() || unsaved).then(|| {
        let soon = world.now() + LOOK_AGAIN;
        next.map_or(soon, |n| n.min(soon))
    }))
}

/// Under the host lock: drops what must not be sent, notes what holds the rest back, and
/// returns what is due with only the limit left to ask about, and the todos to start.
#[allow(clippy::type_complexity)]
fn look(
    host: &mut Host,
    world: &impl World,
    now: u64,
) -> io::Result<(Vec<Ready>, Vec<(String, Scheduled)>)> {
    let waits = |e: &Scheduled| e.waiting();
    if !(host.workspace.scheduled.iter().flatten()).any(|(_, e)| waits(e)) {
        return Ok((vec![], vec![]));
    }
    let mut next = host.workspace.clone();
    next.prune_schedule(now);
    let mut starts = vec![];
    let mut ready = vec![];
    let mut shown = None;
    for (id, entry) in next.scheduled.iter_mut().flatten() {
        let Step::Waiting { hold, again, tried } = &mut entry.step else {
            continue;
        };
        let (held, was_again, was_tried) = (*hold, *again, *tried);
        if let Some(why) = host.workspace.scheduled_refusal(entry) {
            entry.step = Step::Dropped { at: now, why };
            continue;
        }
        let Work::Continue {
            session, terminal, ..
        } = &entry.work
        else {
            if entry.due > now || held == Some(Hold::Missed) {
                continue;
            }
            // Off or asleep when the moment came: whether it still makes sense is the user's.
            if now > entry.due + ON_TIME {
                entry.step = Step::Waiting {
                    hold: Some(Hold::Missed),
                    again: 0,
                    tried: None,
                };
            } else {
                starts.push((id.clone(), entry.clone()));
            }
            continue;
        };
        let due = entry.due <= now;
        let first = was_tried.or(due.then_some(now));
        if first.is_some_and(|t| now.saturating_sub(t) >= GIVE_UP) {
            entry.step = Step::Dropped {
                at: now,
                why: Dropped::GaveUp,
            };
            continue;
        }
        let shown: &Workspace = shown.get_or_insert_with(|| host.snapshot());
        let busy =
            !super::report_back::idle(shown, terminal) || shown.scheduled_refusal(entry).is_some();
        let stands = match () {
            () if due && busy => Some(Hold::Busy),
            () => world.hold(host, terminal),
        };
        let was_screen = matches!(held, Some(Hold::Prompt | Hold::Draft | Hold::Busy));
        entry.step = Step::Waiting {
            hold: stands.or(held.filter(|_| !was_screen)),
            again: was_again,
            tried: first,
        };
        if due && stands.is_none() && was_again <= now {
            let s = (host.workspace.agent_sessions.iter()).find(|s| &s.id == session);
            let error = (host.workspace.content.get(session)).map(|c| c.error.clone());
            if let (Some(s), Some(error)) = (s, error) {
                ready.push(Ready {
                    id: id.clone(),
                    entry: entry.clone(),
                    account: account(s),
                    error,
                });
            }
        }
    }
    if next.scheduled != host.workspace.scheduled {
        host.commit(next)?;
    }
    ready.sort_by(|a, b| {
        (a.entry.due, a.entry.armed, &a.id).cmp(&(b.entry.due, b.entry.armed, &b.id))
    });
    Ok((ready, starts))
}

/// Starts one todo, its outcome written down before and after as for a send.
fn begin(shared: &Shared, world: &impl World, id: &str, entry: &Scheduled) -> io::Result<()> {
    let (Work::Start { task, with }, Some(terminal)) = (&entry.work, entry.start_terminal()) else {
        return Ok(());
    };
    let now = world.now();
    let mut host = lock(shared)?;
    let same = (host.workspace.scheduled.as_ref())
        .and_then(|all| all.get(id))
        .is_some_and(|e| e == entry);
    if !same {
        return Ok(());
    }
    // A launch falls back to another folder when its own is gone. Not here.
    if !Path::new(&with.cwd).is_dir() {
        let why = Dropped::NoFolder;
        return host.set_steps([(id.to_owned(), Step::Dropped { at: now, why })].into_iter());
    }
    host.set_steps([(id.to_owned(), Step::Acting { at: now })].into_iter())?;
    host.scheduler.sending = true;
    drop(host);
    let started = world.start(shared, task, with, terminal);
    let at = world.now();
    let step = match started {
        Ok(()) => Step::Done { at },
        Err(e) => {
            log::warn!("starting due todo {task}: {e}");
            let why = Dropped::Failed;
            Step::Dropped { at, why }
        }
    };
    settle(shared, id, step)
}

fn settle(shared: &Shared, id: &str, step: Step) -> io::Result<()> {
    let mut host = lock(shared)?;
    host.scheduler.sending = false;
    host.scheduler.unsaved.insert(id.to_owned(), step);
    host.settle_unsaved()
}

/// Asks the account, then sends to the first of its conversations the answer lets go on.
fn one_account(
    shared: &Shared,
    world: &impl World,
    account: &Account,
    mine: &[&Ready],
) -> io::Result<()> {
    let queue = |host: &mut Host, ids: &[&Ready], at: u64| {
        host.set_steps(ids.iter().filter_map(|r| {
            let step = waiting(&r.entry, Hold::Queued, at)?;
            Some((r.id.clone(), step))
        }))
    };
    // The last one on this account went out moments ago, perhaps from the host before this.
    {
        let mut host = lock(shared)?;
        let last = host.last_sent(account);
        let now = world.now();
        if let Some(last) = last.filter(|at| now < at + APART && *at <= now) {
            return queue(&mut host, mine, last + APART);
        }
    }
    let reading = world.read(account);
    let now = world.now();
    let mut host = lock(shared)?;
    let reading = match reading {
        Ok(reading) => reading,
        Err(e) => {
            log::warn!("scheduled sends: reading {:?} limits: {e}", account.agent);
            return host.set_steps(mine.iter().filter_map(|r| {
                let step = waiting(&r.entry, Hold::Unread, now + UNREAD_AGAIN)?;
                Some((r.id.clone(), step))
            }));
        }
    };
    let (mut open, mut spent) = (vec![], vec![]);
    for r in mine {
        match quota_limit::room(&reading.quota, reading.allowed, &r.error, now) {
            Room::Open => open.push(*r),
            Room::Spent(until) => {
                let at = until.map_or(now + SPENT_AGAIN, |at| at + 60);
                if let Some(step) = waiting(&r.entry, Hold::Spent(until), at) {
                    spent.push((r.id.clone(), step));
                }
            }
        }
    }
    host.set_steps(spent.into_iter())?;
    let Some((first, rest)) = open.split_first() else {
        return Ok(());
    };
    queue(&mut host, rest, now + APART)?;
    // The answer took seconds: the user may have unticked it, or gone on by hand.
    let same = (host.workspace.scheduled.as_ref())
        .and_then(|all| all.get(&first.id))
        .is_some_and(|e| *e == first.entry);
    let Work::Continue {
        session, terminal, ..
    } = &first.entry.work
    else {
        return Ok(());
    };
    if !same
        || host.workspace.scheduled_refusal(&first.entry).is_some()
        || world.hold(&host, terminal).is_some()
    {
        return Ok(());
    }
    let target = ControlTarget {
        session: session.clone(),
        turn: (host.workspace.current_turn(session))
            .unwrap_or_default()
            .into(),
    };
    // Stored first. A send that cannot be written down does not happen.
    host.set_steps([(first.id.clone(), Step::Acting { at: now })].into_iter())?;
    host.scheduler.sending = true;
    drop(host);
    let sent = world.send(shared, terminal, &target);
    let at = world.now();
    let step = match sent {
        Ok(()) => Step::Done { at },
        // Proven not typed: something came up in between. Looked at again in a minute.
        Err(e) if not_typed_error(&e) => {
            log::info!("scheduled send to {terminal} held back: {e}");
            waiting(&first.entry, Hold::Busy, at + LOOK_AGAIN)
                .unwrap_or_else(|| first.entry.step.clone())
        }
        Err(e) => {
            log::warn!("scheduled send to {terminal} not confirmed: {e}");
            Step::Dropped {
                at,
                why: Dropped::Unsure,
            }
        }
    };
    settle(shared, &first.id, step)
}

/// `entry` waiting on, held back by `hold` until `again`. None once it no longer waits.
fn waiting(entry: &Scheduled, hold: Hold, again: u64) -> Option<Step> {
    match entry.step {
        Step::Waiting { tried, .. } => Some(Step::Waiting {
            hold: Some(hold),
            again,
            tried,
        }),
        _ => None,
    }
}

fn account(s: &AgentSession) -> Account {
    let limits = adapter(s.runtime).limits();
    Account {
        agent: s.runtime,
        home: limits.and_then(|l| l.home(Path::new(&s.transcript))),
    }
}

impl Host {
    /// Text that was not typed in a pane is on its way into one, its outcome not written yet.
    pub(super) fn typing_for_someone(&self) -> bool {
        self.report_back.is_sending() || self.scheduler.sending || once::is_sending()
    }
    /// Moves waiting entries on, all in one commit; one unticked meanwhile stays gone.
    fn set_steps(&mut self, steps: impl Iterator<Item = (String, Step)>) -> io::Result<()> {
        let mut next = self.workspace.clone();
        for (id, step) in steps {
            if let Some(entry) = next.scheduled.as_mut().and_then(|all| all.get_mut(&id)) {
                entry.step = step;
            }
        }
        if next.scheduled == self.workspace.scheduled {
            return Ok(());
        }
        self.commit(next)
    }
    /// Writes outcomes the store has not taken yet; until it does nothing else is sent.
    fn settle_unsaved(&mut self) -> io::Result<()> {
        let unsaved = self.scheduler.unsaved.clone();
        self.set_steps(unsaved.into_iter())?;
        self.scheduler.unsaved.clear();
        Ok(())
    }
    fn last_sent(&self, to: &Account) -> Option<u64> {
        (self.workspace.scheduled.iter().flatten())
            .filter_map(|(_, e)| match e.step {
                Step::Done { at }
                | Step::Dropped {
                    at,
                    why: Dropped::Unsure,
                } => Some((at, e.session()?)),
                _ => None,
            })
            .filter(|(_, session)| {
                (self.workspace.agent_sessions.iter())
                    .any(|s| s.id == *session && account(s) == *to)
            })
            .map(|(at, _)| at)
            .max()
    }
}

/// What on `terminal`'s screen a message must not land on.
fn screen_hold(host: &Host, terminal: &str) -> Option<Hold> {
    let Some(live) = host.terminals.get(terminal) else {
        return Some(Hold::Busy);
    };
    let Ok(live) = lock(live) else {
        return Some(Hold::Busy);
    };
    if prompt_shown(host, &live, terminal) {
        return Some(Hold::Prompt);
    }
    match composer(&live.vt) {
        Ok(Composer::Choice) => Some(Hold::Prompt),
        Ok(Composer::Empty) => {
            let typing = live.input_at.is_some_and(|at| at.elapsed() < TYPED_LATELY);
            typing.then_some(Hold::Busy)
        }
        _ => Some(Hold::Draft),
    }
}

/// For the writer, right before the first byte.
pub(super) fn box_empty(host: &Host, terminal: &str) -> io::Result<()> {
    let live =
        (host.terminals.get(terminal)).ok_or_else(|| io::Error::other("terminal not found"))?;
    match composer(&lock(live)?.vt)? {
        Composer::Empty => Ok(()),
        _ => Err(io::Error::other(t!("终端输入框里有没发的字，没有发送"))),
    }
}
