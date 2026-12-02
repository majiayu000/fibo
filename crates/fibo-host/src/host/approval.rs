//! Answers the prompt a client saw, with the live key chosen by the terminal writer.
use super::*;
use fibo_remote::protocol::Ask;

pub(super) fn gone() -> io::Error {
    io::Error::other(t!("画面上已经没有这个审批了，可能已经答过"))
}

pub(super) fn verify(answer: &ApprovalAnswer, ask: &Ask) -> io::Result<()> {
    if ask.question != answer.question {
        return Err(gone());
    }
    if answer.subject.as_ref().is_some_and(|s| s != &ask.subject)
        || answer.detail.as_ref().is_some_and(|d| d != &ask.detail)
    {
        return Err(io::Error::other(t!(
            "画面上的审批已经换了一条，请重新看一眼"
        )));
    }
    if answer
        .always_label
        .as_deref()
        .is_some_and(|label| ask.always.as_deref() != Some(label))
    {
        return Err(io::Error::other(t!("菜单上这一项已经变了，请重新看一眼")));
    }
    Ok(())
}

fn screen(
    host: &Host,
    id: &str,
    live: &live::Live,
) -> io::Result<Option<(crate::screen_rules::Explained, Ask)>> {
    let rules = host
        .workspace
        .current_agent(id)
        .map_or_else(crate::screen_rules::default_rules, |s| {
            crate::screen_rules::rules(s.runtime)
        });
    // Choose only from the viewport. Read the full subject above it for the comparison.
    let tail = live.vt.tail_text(usize::from(live.rows))?;
    let seen = crate::screen_rules::explain(rules, &tail);
    if seen.approval().is_none() {
        return Ok(None);
    }
    let tail = live.vt.tail_text(400)?;
    let ask = crate::screen_ask::described_approval(&seen, &tail)?;
    Ok(Some((seen, ask)))
}

fn key(answer: &ApprovalAnswer, seen: &crate::screen_rules::Explained) -> io::Result<Vec<u8>> {
    if answer.always {
        return seen
            .always_key()
            .map(String::into_bytes)
            .ok_or_else(|| io::Error::other(t!("这个审批没有「不再询问」这一项")));
    }
    if answer.allow && !seen.cursor_on_first() {
        return Err(io::Error::other(t!("光标不在第一个选项上，请打开画面回答")));
    }
    Ok(vec![if answer.allow { b'\r' } else { b'\x1b' }])
}

fn check_target(host: &Host, id: &str, target: Option<&ControlTarget>) -> io::Result<()> {
    if let Some(target) = target {
        client::agent_control::session(&host.workspace, id, target)?;
    }
    Ok(())
}

pub(super) fn answer(shared: &Shared, answer: ApprovalAnswer) -> io::Result<()> {
    if let Some(done) = http_ask::answer(shared, &answer) {
        return done;
    }
    let id = answer.id.clone();
    let target = answer.target.clone();
    let terminal = lock(shared)?
        .terminals
        .get(&id)
        .cloned()
        .ok_or_else(|| io::Error::other("terminal not found"))?;
    let input = lock(&terminal)?.input.clone();
    let weak = Arc::downgrade(shared);
    let queued_terminal = terminal.clone();
    let (observed, confirmed) = std::sync::mpsc::channel();
    input.write_from(move || {
        let shared = weak
            .upgrade()
            .ok_or_else(|| io::Error::other("host closed"))?;
        let host = lock(&shared)?;
        check_target(&host, &answer.id, answer.target.as_ref())?;
        if !host
            .terminals
            .get(&answer.id)
            .is_some_and(|current| Arc::ptr_eq(current, &queued_terminal))
        {
            return Err(gone());
        }
        let mut live = lock(&queued_terminal)?;
        if live.exited {
            return Err(io::Error::other("terminal has exited"));
        }
        let (seen, ask) = screen(&host, &answer.id, &live)?.ok_or_else(gone)?;
        verify(&answer, &ask)?;
        let bytes = key(&answer, &seen)?;
        live.input_at = Some(Instant::now());
        let _ = observed.send(ask);
        Ok(bytes)
    })?;
    let observed = confirmed.recv().map_err(|_| gone())?;
    let mut host = lock(shared)?;
    if check_target(&host, &id, target.as_ref()).is_err()
        || !host
            .terminals
            .get(&id)
            .is_some_and(|current| Arc::ptr_eq(current, &terminal))
    {
        return Ok(());
    }
    // A delivered answer stays successful if its replacement cannot be read.
    let current = lock(&terminal).and_then(|live| screen(&host, &id, &live));
    if current.is_ok_and(|prompt| prompt.is_none_or(|(_, ask)| ask == observed)) {
        host.answer_screen_wait(&id)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scoped_answer_uses_the_owner_and_turn_of_its_terminal() {
        let (mut host, root) = crate::host::tests::fixture();
        host.workspace.agent_sessions =
            vec![crate::host::tests::session("fixture", 1, Some("t"), true)];
        let target = ControlTarget {
            session: "fixture".into(),
            turn: String::new(),
        };
        assert!(check_target(&host, "t", Some(&target)).is_ok());
        assert!(check_target(&host, "other", Some(&target)).is_err());
        let mut target = target;
        target.turn = "a different round".into();
        assert!(check_target(&host, "t", Some(&target)).is_err());
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_known_approval_compares_the_displayed_details() {
        let ask = Ask {
            question: "Allow this edit?".into(),
            subject: "README".into(),
            detail: "Change one sentence".into(),
            always: Some("Always allow this kind of edit".into()),
            ..Default::default()
        };
        let mut expected = ApprovalAnswer {
            question: ask.question.clone(),
            subject: Some(ask.subject.clone()),
            detail: Some(ask.detail.clone()),
            always_label: ask.always.clone(),
            ..Default::default()
        };
        assert!(verify(&expected, &ask).is_ok());
        expected.detail = Some("Adjust formatting".into());
        assert!(verify(&expected, &ask).is_err());
        expected.detail = Some(ask.detail.clone());
        expected.always_label = Some("Always allow every edit".into());
        assert!(verify(&expected, &ask).is_err());
    }
}
