//! A follow-up reply is never an ordinary chat send. Bracketed paste selects
//! Other in Codex, even for a single digit. Enter is a separate, checked write.
use super::*;
use crate::screen_lines::follow_up::Question;
use fibo_core::terminal::libghostty_vt::terminal::Mode;

pub(super) fn not_submitted() -> io::Error {
    io::Error::other(t!("文字已粘贴，无法确认仍在原题，未按回车，请检查终端"))
}

pub(in crate::host) fn reply(
    shared: &Shared,
    id: String,
    target: ControlTarget,
    instance: String,
    answer: String,
) -> io::Result<()> {
    if answer.trim().is_empty() || answer.chars().any(|c| c.is_control() && c != '\n') {
        return Err(io::Error::other(t!("请填写非空答案，不要包含终端控制字符")));
    }
    if answer.len() > 64 * 1024 {
        return Err(io::Error::other(t!("单次输入超过 64 KiB")));
    }
    let terminal = lock(shared)?
        .terminals
        .get(&id)
        .cloned()
        .ok_or_else(changed)?;
    let agent = client::agent_control::session(&lock(shared)?.workspace, &id, &target)?.runtime;
    if crate::agents::adapter(agent).own_answer_row() {
        return own::reply(shared, id, agent, target, instance, answer, terminal);
    }
    let input = lock(&terminal)?.input.clone();
    let _message = input.begin_message()?;
    let weak = Arc::downgrade(shared);
    let check = {
        let id = id.clone();
        let terminal = terminal.clone();
        move |host: &Host| {
            let session = client::agent_control::session(&host.workspace, &id, &target)?;
            if host.http_ask(&id).is_some()
                || !host
                    .terminals
                    .get(&id)
                    .is_some_and(|t| Arc::ptr_eq(t, &terminal))
            {
                return Err(changed());
            }
            Ok(session.runtime)
        }
    };
    let counter = input.input_counter();
    let (tx, rx) = std::sync::mpsc::channel();
    let prepare = {
        let check = check.clone();
        let instance = instance.clone();
        let counter = counter.clone();
        let terminal = terminal.clone();
        let id = id.clone();
        let bytes = format!("\x1b[200~{answer}\x1b[201~").into_bytes();
        move || {
            let shared = weak.upgrade().ok_or_else(changed)?;
            let host = lock(&shared)?;
            let agent = check(&host)?;
            let mut live = lock(&terminal)?;
            let tail = live.vt.tail_text(usize::from(live.rows))?;
            let seen = crate::screen_rules::explain(crate::screen_rules::rules(agent), &tail);
            if !seen.open_question()
                || !live
                    .vt
                    .terminal()
                    .mode(Mode::BRACKETED_PASTE)
                    .unwrap_or(false)
            {
                return Err(changed());
            }
            let question = Question::read(&tail)
                .filter(Question::empty)
                .ok_or_else(changed)?;
            host.check_screen_action(&id, &instance, &seen, &live)?;
            let at = Instant::now();
            live.input_at = Some(at);
            let _ = tx.send((agent, question, at, counter.load(Ordering::Relaxed)));
            Ok(bytes)
        }
    };
    input.write_from(prepare)?;
    let (agent, before, at, count) = rx.recv().map_err(|_| not_submitted())?;
    // A busy CLI may take a few frames to paint the paste. Never sleep with
    // the host, terminal or PTY writer locked. The writer checks once more.
    let echoed = {
        let terminal = terminal.clone();
        move || -> io::Result<bool> {
            let live = lock(&terminal)?;
            if live.input_at != Some(at) || counter.load(Ordering::Relaxed) != count.wrapping_add(1)
            {
                return Err(not_submitted());
            }
            let tail = live.vt.tail_text(usize::from(live.rows))?;
            let now = Question::read(&tail).ok_or_else(not_submitted)?;
            if now == before {
                return Ok(false);
            }
            if !now.echoed(&before, &answer) {
                return Err(not_submitted());
            }
            Ok(true)
        }
    };
    while !echoed()? {
        if at.elapsed() >= Duration::from_secs(2) {
            return Err(not_submitted());
        }
        thread::sleep(Duration::from_millis(25));
    }
    let weak = Arc::downgrade(shared);
    let finish = id.clone();
    input.write_checked(b"\r".to_vec(), move || {
        let shared = weak.upgrade().ok_or_else(not_submitted)?;
        let host = lock(&shared)?;
        if check(&host).map_err(|_| not_submitted())? != agent
            || host.wait_instance(&finish).as_deref() != Some(&instance)
            || !echoed()?
            || !host.owns_input(&finish, &*lock(&terminal)?)
        {
            return Err(not_submitted());
        }
        Ok(())
    })?;
    approval::finish_display(&mut *lock(shared)?, &id, at);
    Ok(())
}
