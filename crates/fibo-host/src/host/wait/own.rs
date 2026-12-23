//! The user's own answer to Claude Code's single-choice question. ↓ to the row for it, a
//! paste, Enter: each is its own checked write, made only after the screen shows what the one
//! before it did. Nothing is pasted before that row has the cursor, and Enter goes in only
//! once the row reads back exactly the words sent.
use super::reply::not_submitted;
use super::*;
use crate::host::LiveTerminal;
use crate::screen_lines::own_answer::{OwnAnswer, PLACEHOLDER};
use fibo_core::terminal::libghostty_vt::terminal::Mode;

/// How long the CLI gets to draw one key or the paste.
const DRAWN: Duration = Duration::from_secs(2);

/// Whether the menu on screen ends in the row for the user's own words, as last read. The
/// strict reading of its layout is made again under the writer's lock.
pub(in crate::host) fn takes_own_answer(agent: Agent, seen: &Explained) -> bool {
    crate::agents::adapter(agent).own_answer_row()
        && seen.rule().is_some_and(|r| r.id == "choice")
        && !numbered_choices(seen).is_empty()
        && seen.found.as_ref().is_ok_and(|hit| {
            (hit.evidence.iter().rev())
                .find_map(|l| crate::screen_rules::option(l))
                .is_some_and(|(_, _, words)| words == PLACEHOLDER)
        })
}

/// What one write was made against, for the next to be compared with.
#[derive(Clone)]
struct Step {
    menu: OwnAnswer,
    at: Instant,
    /// The terminal's input count once this write is in. Any more is somebody else's.
    count: u64,
}

struct Field {
    id: String,
    agent: Agent,
    target: ControlTarget,
    terminal: LiveTerminal,
    counter: Arc<std::sync::atomic::AtomicU64>,
}

impl Field {
    /// The question's conversation still runs in this very terminal.
    fn check(&self, host: &Host) -> io::Result<()> {
        let session = client::agent_control::session(&host.workspace, &self.id, &self.target)?;
        if session.runtime != self.agent
            || host.http_ask(&self.id).is_some()
            || !host
                .terminals
                .get(&self.id)
                .is_some_and(|t| Arc::ptr_eq(t, &self.terminal))
        {
            return Err(changed());
        }
        Ok(())
    }

    /// The menu now, provided only our own last write came in since `last`.
    fn menu(&self, live: &Live, last: &Step) -> Option<OwnAnswer> {
        if live.exited
            || live.input_at != Some(last.at)
            || self.counter.load(Ordering::Relaxed) != last.count
        {
            return None;
        }
        OwnAnswer::read(&live.vt.tail_text(usize::from(live.rows)).ok()?)
            .filter(|now| now.same_question(&last.menu))
    }

    /// Waits, no lock held in between, until `done` holds of the menu; false when it does not
    /// in time, or someone typed.
    fn until(&self, last: &Step, done: impl Fn(&OwnAnswer) -> bool) -> io::Result<bool> {
        while last.at.elapsed() < DRAWN {
            // The lock ends with this line: the reader needs it to draw the next frame.
            let now = self.menu(&*lock(&self.terminal)?, last);
            if now.is_some_and(|now| done(&now)) {
                return Ok(true);
            }
            // Half a frame reads as no menu, so only the time decides that it is gone.
            thread::sleep(Duration::from_millis(25));
        }
        Ok(false)
    }
}

pub(super) fn reply(
    shared: &Shared,
    id: String,
    agent: Agent,
    target: ControlTarget,
    instance: String,
    answer: String,
    terminal: LiveTerminal,
) -> io::Result<()> {
    let input = lock(&terminal)?.input.clone();
    let _message = input.begin_message()?;
    let field = Arc::new(Field {
        id: id.clone(),
        agent,
        target,
        terminal,
        counter: input.input_counter(),
    });
    let mut last: Option<Step> = None;
    let pasted = loop {
        let (tx, rx) = std::sync::mpsc::channel();
        let (weak, field_now, before) = (Arc::downgrade(shared), field.clone(), last.clone());
        let (instance, answer_now) = (instance.clone(), answer.clone());
        input.write_from(move || {
            let shared = weak.upgrade().ok_or_else(changed)?;
            let host = lock(&shared)?;
            field_now.check(&host)?;
            let mut live = lock(&field_now.terminal)?;
            let menu = match &before {
                // The first write acts on what the phone showed, the later ones on that.
                None => {
                    let tail = live.vt.tail_text(usize::from(live.rows))?;
                    let rules = crate::screen_rules::rules(field_now.agent);
                    let seen = crate::screen_rules::explain(rules, &tail);
                    host.check_screen_action(&field_now.id, &instance, &seen, &live)?;
                    if !takes_own_answer(field_now.agent, &seen) {
                        return Err(changed());
                    }
                    let labels = numbered_choices(&seen);
                    OwnAnswer::read(&tail).filter(|menu| menu.offers(&labels))
                }
                Some(last) => field_now.menu(&live, last),
            };
            let menu = menu.filter(OwnAnswer::empty).ok_or_else(changed)?;
            let mode = |m| live.vt.terminal().mode(m).unwrap_or(false);
            if !mode(Mode::BRACKETED_PASTE) || !host.owns_input(&field_now.id, &live) {
                return Err(changed());
            }
            let bytes = if menu.focused() {
                format!("\x1b[200~{answer_now}\x1b[201~").into_bytes()
            } else {
                client::key_bytes("down", mode(Mode::DECCKM))?
            };
            let at = Instant::now();
            live.input_at = Some(at);
            let count = field_now.counter.load(Ordering::Relaxed).wrapping_add(1);
            let _ = tx.send(Step { menu, at, count });
            Ok(bytes)
        })?;
        let step = rx.recv().map_err(|_| changed())?;
        if step.menu.focused() {
            if !field.until(&step, |now| now.echoed(&step.menu, &answer))? {
                return Err(not_submitted());
            }
            break step;
        }
        if !field.until(&step, |now| now.below(&step.menu))? {
            return Err(io::Error::other(t!(
                "没有移到自己填写的那一行，没有填写，请检查终端"
            )));
        }
        last = Some(step);
    };
    let entered = Instant::now();
    let weak = Arc::downgrade(shared);
    input.write_checked(b"\r".to_vec(), move || {
        let shared = weak.upgrade().ok_or_else(not_submitted)?;
        let host = lock(&shared)?;
        field.check(&host).map_err(|_| not_submitted())?;
        let live = lock(&field.terminal)?;
        let still = (field.menu(&live, &pasted)).is_some_and(|m| m.echoed(&pasted.menu, &answer));
        if !still || !host.owns_input(&field.id, &live) {
            return Err(not_submitted());
        }
        Ok(())
    })?;
    approval::finish_display(&mut *lock(shared)?, &id, entered);
    Ok(())
}
