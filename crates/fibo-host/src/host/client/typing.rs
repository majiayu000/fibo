//! Text, named keys and raw input typed into a terminal from outside its pane.
use super::*;

pub(in crate::host) mod draft;
pub(super) mod say;
pub(in crate::host) use say::{prompt_shown, send_scheduled};

/// A paste from outside the app, plus Enter as its own write: an Agent that sees the
/// Enter inside the paste would take it as a newline in the prompt, not a submit.
pub(in crate::host) fn send_text(
    shared: &Shared,
    id: &str,
    text: &str,
    submit: bool,
    session: Option<&str>,
) -> io::Result<()> {
    send_message(
        shared,
        id,
        text,
        submit.then_some(b"\r".as_slice()),
        MessageTarget::Session(session),
    )
}

/// Reports are addressed to a parent conversation. The turn is captured when it became
/// idle, so delayed writes do not go through while that conversation is working again.
pub(in crate::host) fn send_report(
    shared: &Shared,
    id: &str,
    text: &str,
    target: &ControlTarget,
) -> io::Result<()> {
    send_message(shared, id, text, Some(b"\r"), MessageTarget::Report(target))
}

pub(in crate::host) fn send_turn(
    shared: &Shared,
    id: &str,
    text: &str,
    steer: bool,
    session: Option<&str>,
) -> io::Result<()> {
    let key = turn_submit(shared, id, text, steer).map_err(not_typed)?;
    send_message(shared, id, text, Some(key), MessageTarget::Session(session))
}

pub(super) fn turn_submit(
    shared: &Shared,
    id: &str,
    text: &str,
    steer: bool,
) -> io::Result<&'static [u8]> {
    let host = lock(shared)?;
    let agent = host
        .workspace
        .current_agent(id)
        .map(|s| s.runtime)
        .or_else(|| host.recognition.terminal_agents.get(id).copied());
    let keys = agent
        .and_then(|a| crate::agent_adapter(a).turn_keys())
        .ok_or_else(|| io::Error::other(t!("这个 Agent 分不出排队和马上发，直接发送就好")))?;
    if steer && text.is_empty() && !keys.send_now {
        return Err(io::Error::other(t!(
            "这个 Agent 要等手头这一步做完才会读排队的消息"
        )));
    }
    Ok(if steer { keys.steer } else { keys.queue })
}

pub(super) fn paste_for(
    shared: &Shared,
    id: &str,
    text: &str,
    target: Option<&ControlTarget>,
) -> io::Result<()> {
    let target = target.map_or(MessageTarget::Session(None), MessageTarget::Control);
    send_message(shared, id, text, None, target)
}

pub(super) fn send_queued_turn(
    shared: &Shared,
    id: &str,
    target: &ControlTarget,
) -> io::Result<()> {
    let started = Instant::now();
    let (terminal, key) = {
        let host = lock(shared)?;
        // A local command can be running on screen before Claude logs a new turn.
        let facts = host.snapshot();
        let session = agent_control::session(&facts, id, target)?;
        let state = fibo_core::status::of(&facts, session, fibo_core::content::now());
        if state.phase() != fibo_core::status::Phase::Working {
            return Err(io::Error::other(t!(
                "这一轮已经结束，排队的消息没有立刻发送"
            )));
        }
        let key = crate::agent_adapter(session.runtime)
            .turn_keys()
            .filter(|keys| keys.send_now)
            .ok_or_else(|| io::Error::other(t!("这个 Agent 要等手头这一步做完才会读排队的消息")))?
            .steer;
        let terminal = host
            .terminals
            .get(id)
            .ok_or_else(|| io::Error::other("terminal not found"))?;
        let mut live = lock(terminal)?;
        if live.exited {
            return Err(io::Error::other("terminal has exited"));
        }
        message_allowed(&host, &live, id).map_err(not_typed)?;
        live.input_at = Some(Instant::now());
        (Arc::clone(terminal), key)
    };
    let expected = target.clone();
    write_message_checked(shared, &terminal, id, key, false, move |host, id| {
        let facts = host.snapshot();
        let session = agent_control::session(&facts, id, &expected)?;
        let state = fibo_core::status::of(&facts, session, fibo_core::content::now());
        if state.phase() != fibo_core::status::Phase::Working {
            return Err(io::Error::other(t!("这一轮已经结束，没有发出按键")));
        }
        Ok(())
    })?;
    typed_control(shared, id, key.contains(&b'\r'), Some(target), started)
}

#[derive(Clone, Copy)]
pub(super) enum MessageTarget<'a> {
    Session(Option<&'a str>),
    /// As `Session`, and only into an input box with nobody's words in it.
    UnlessDraft(Option<&'a str>),
    Control(&'a ControlTarget),
    Report(&'a ControlTarget),
    Pictures(&'a pictures::Target),
}

pub(super) fn send_message(
    shared: &Shared,
    id: &str,
    text: &str,
    submit: Option<&[u8]>,
    scope: MessageTarget<'_>,
) -> io::Result<()> {
    let started = Instant::now();
    let checked = || -> io::Result<_> {
        if text.contains('\x1b') {
            return Err(io::Error::other(t!("文本包含终端控制字符")));
        }
        if text.len() > 64 * 1024 {
            return Err(io::Error::other(t!("单次输入超过 64 KiB")));
        }
        let terminal = lock(shared)?
            .terminals
            .get(id)
            .cloned()
            .ok_or_else(|| io::Error::other("terminal not found"))?;
        let input = lock(&terminal)?.input.clone();
        Ok((terminal, input))
    };
    let (terminal, input) = checked().map_err(not_typed)?;
    let (scope, unless_draft) = match scope {
        MessageTarget::UnlessDraft(session) => (MessageTarget::Session(session), true),
        MessageTarget::Pictures(target) => (scope, target.unless_draft),
        // Its starter may be somebody's to talk to (总管): what they are typing there would go
        // out joined to the report. It stays queued until the box is empty.
        MessageTarget::Report(_) => (scope, true),
        _ => (scope, false),
    };
    let _message = input.begin_message().map_err(not_typed)?;
    let typing = message_to_type(&*lock(shared)?, &terminal, id, text, scope, unless_draft)
        .map_err(not_typed)?;
    // Release host and terminal locks: a busy program reads once its output is taken.
    let write_session = |session: Option<&str>, bytes, pasting| {
        let session = session.map(str::to_owned);
        write_message_checked(shared, &terminal, id, bytes, pasting, move |host, id| {
            if pasting && unless_draft {
                draft::none_left(host, id)?;
            }
            check_session(&host.workspace, id, session.as_deref())
        })
    };
    if let Some(bytes) = typing {
        match scope {
            MessageTarget::Report(target) => {
                write_report(shared, &terminal, id, target, bytes, true)?
            }
            MessageTarget::Pictures(target) => target.write(shared, id, bytes, true)?,
            MessageTarget::Control(target) => {
                agent_control::write(shared, &input, id, Some(target), bytes)?;
            }
            MessageTarget::UnlessDraft(session) | MessageTarget::Session(session) => {
                write_session(session, bytes.into_bytes(), true)?;
                if let Some(session) = session {
                    record_session_input(shared, id, session, false, started);
                }
            }
        }
        // Do not clear a prompt that appeared during a report or attachment paste.
        match scope {
            MessageTarget::Session(None) => typed(shared, id, false, started)?,
            MessageTarget::Control(target) => {
                typed_control(shared, id, false, Some(target), started)?
            }
            MessageTarget::Session(Some(_))
            | MessageTarget::UnlessDraft(_)
            | MessageTarget::Report(_)
            | MessageTarget::Pictures(_) => {}
        }
    }
    let Some(submit) = submit else {
        return Ok(());
    };
    // Long enough for an Agent's paste handling to finish before Enter arrives.
    thread::sleep(Duration::from_millis(150));
    let session = match scope {
        MessageTarget::Report(target) => {
            return write_report(shared, &terminal, id, target, submit, false);
        }
        MessageTarget::Pictures(target) => {
            target.write(shared, id, submit, false)?;
            // The message already went into the right pane. Status bookkeeping must
            // not make its receipt report a failure because the turn advanced.
            if let Err(error) = typed_control(
                shared,
                id,
                submit.contains(&b'\r'),
                target.control.as_ref(),
                started,
            ) {
                log::warn!("terminal {id}: recording a sent image message: {error}");
            }
            return Ok(());
        }
        MessageTarget::Session(session) => session,
        MessageTarget::Control(_) => unreachable!("a scoped paste has no submit key"),
        MessageTarget::UnlessDraft(_) => unreachable!("became a session above"),
    };
    write_session(session, submit.to_vec(), false)?;
    let entered = submit.contains(&b'\r');
    if let Some(session) = session {
        record_session_input(shared, id, session, entered, started);
        Ok(())
    } else {
        typed(shared, id, entered, started)
    }
}

/// The bytes `text` becomes in this terminal now, or why it may not be typed there. Nothing
/// has been written yet, so every refusal here leaves the message's request id usable.
fn message_to_type(
    host: &Host,
    terminal: &LiveTerminal,
    id: &str,
    text: &str,
    scope: MessageTarget<'_>,
    unless_draft: bool,
) -> io::Result<Option<String>> {
    match scope {
        MessageTarget::Session(session) | MessageTarget::UnlessDraft(session) => {
            check_session(&host.workspace, id, session)?
        }
        MessageTarget::Control(target) | MessageTarget::Report(target) => {
            agent_control::session(&host.workspace, id, target)?;
        }
        MessageTarget::Pictures(target) => target.check(host, id)?,
    }
    let mut live = lock(terminal)?;
    if live.exited {
        return Err(io::Error::other("terminal has exited"));
    }
    message_allowed(host, &live, id)?;
    if unless_draft {
        draft::none_in(host, id, &live)?;
    }
    if text.is_empty() {
        return Ok(None);
    }
    let bracketed = live
        .vt
        .terminal()
        .mode(fibo_core::terminal::libghostty_vt::terminal::Mode::BRACKETED_PASTE)
        .unwrap_or(false);
    let bytes = if bracketed {
        format!("\x1b[200~{text}\x1b[201~")
    } else if text.contains(['\n', '\r']) {
        return Err(io::Error::other(t!("程序未启用安全粘贴，不能发送多行文本")));
    } else {
        text.to_owned()
    };
    live.input_at = Some(Instant::now());
    Ok(Some(bytes))
}

fn report_allowed(host: &Host, id: &str, target: &ControlTarget) -> io::Result<()> {
    let current = host.snapshot();
    agent_control::session(&current, id, target)?;
    if !super::super::report_back::idle(&current, id) {
        return Err(io::Error::other(t!("父对话正在忙，稍后再发子 Agent 汇报")));
    }
    Ok(())
}

fn write_report(
    shared: &Shared,
    terminal: &LiveTerminal,
    id: &str,
    target: &ControlTarget,
    bytes: impl Into<Vec<u8>>,
    pasting: bool,
) -> io::Result<()> {
    let target = target.clone();
    write_message_checked(shared, terminal, id, bytes, pasting, move |host, id| {
        if pasting {
            draft::none_left(host, id)?;
        }
        report_allowed(host, id, &target)
    })
}

pub(super) fn write_message_checked(
    shared: &Shared,
    terminal: &LiveTerminal,
    id: &str,
    bytes: impl Into<Vec<u8>>,
    pasting: bool,
    scope: impl FnOnce(&Host, &str) -> io::Result<()> + Send + 'static,
) -> io::Result<()> {
    let input = lock(terminal)?.input.clone();
    let terminal = Arc::clone(terminal);
    let shared = Arc::downgrade(shared);
    let id = id.to_owned();
    input.write_checked(bytes, move || {
        let check = || {
            let shared = shared
                .upgrade()
                .ok_or_else(|| io::Error::other("host closed"))?;
            let host = lock(&shared)?;
            scope(&host, &id)?;
            if !host
                .terminals
                .get(&id)
                .is_some_and(|t| Arc::ptr_eq(t, &terminal))
            {
                return Err(io::Error::other("terminal has changed"));
            }
            let live = lock(&terminal)?;
            if live.exited {
                return Err(io::Error::other("terminal has exited"));
            }
            message_allowed(&host, &live, &id)
        };
        // Only a failed guard before the paste proves that no bytes entered the PTY.
        check().map_err(|e| if pasting { not_typed(e) } else { e })
    })
}

pub(in crate::host) fn not_typed(e: io::Error) -> io::Error {
    if not_typed_error(&e) {
        return e;
    }
    io::Error::other(NotTyped {
        why: e.to_string(),
        draft: None,
    })
}

pub(in crate::host) fn not_typed_error(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<NotTyped>())
}

/// A message refused before any of it was typed. Its request id is not used up
/// (`once`): the same message sent again after the prompt is answered gets typed.
#[derive(Debug)]
pub(in crate::host) struct NotTyped {
    why: String,
    /// The words found in the input box, when they are why.
    draft: Option<String>,
}
impl std::fmt::Display for NotTyped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}
impl std::error::Error for NotTyped {}

/// Inspect the current screen under the same locks used to write the message.
/// The second call catches an approval appearing while the paste is being handled.
fn message_allowed(host: &Host, live: &live::Live, id: &str) -> io::Result<()> {
    use crate::screen_lines::{open_menu_at_bottom, OpenMenu};
    let tail = live.vt.tail_text(usize::from(live.rows))?;
    // An open menu counts even when no rule read its question: a narrow pane once wrapped
    // Codex's question, and the message's Enter approved a command (11-17 walk).
    let menu = open_menu_at_bottom(&tail);
    if crate::screen_ask::trust_screen(&tail).is_some() || menu == Some(OpenMenu::Trust) {
        return Err(io::Error::other(t!(
            "它在等你决定要不要信任这个文件夹，答完才能发消息"
        )));
    }
    // Enter would pick 「Update now」 there, the option it starts on.
    if crate::screen_ask::update_screen(&tail).is_some() {
        return Err(io::Error::other(t!("它在问要不要更新，答完才能发消息")));
    }
    // A digit of the message picks an option there, and 2 trusts every hook.
    if crate::screen_ask::hooks_open(&tail) {
        return Err(io::Error::other(t!("它有 hook 要审，答完才能发消息")));
    }
    let rules = host
        .workspace
        .current_agent(id)
        .map(|s| s.runtime)
        .map_or_else(
            crate::screen_rules::default_rules,
            crate::screen_rules::rules,
        );
    let seen = crate::screen_rules::explain(rules, &tail);
    let approval = host.http_ask(id).is_some() || seen.blocks_chat_input();
    // A numbered choice or plan can take Enter even when option 1 isn't
    // "Yes". A plain request for text has no numbered menu.
    if !approval
        && (crate::screen_lines::codex_submit(&tail)
            || seen.display_only()
            // A folded follow-up leaves the main composer focused. Once opened,
            // only its scoped answer may paste there, including text-only questions.
            || seen.rule().is_some_and(|rule| rule.menu.side != crate::screen_rules::Side::None))
    {
        return Err(io::Error::other(t!(
            "它在等你选择，请先处理菜单，再检查输入框"
        )));
    }
    if approval || menu == Some(OpenMenu::Approval) {
        return Err(io::Error::other(t!(
            "它在等你审批，先允许或拒绝，再发送消息"
        )));
    }
    Ok(())
}
pub(super) fn check_session(
    workspace: &Workspace,
    id: &str,
    expected: Option<&str>,
) -> io::Result<()> {
    if let Some(expected) = expected {
        if workspace.current_agent(id).map(|s| s.id.as_str()) != Some(expected) {
            return Err(io::Error::other(t!(
                "原对话已离开这个终端，消息未继续发送，请打开原对话处理"
            )));
        }
    }
    Ok(())
}
/// The bytes a key sends: arrows as the program asked for them (DECCKM), `ctrl-x` as
/// its control code, any other single character as itself.
pub(in crate::host) fn key_bytes(key: &str, application_cursor: bool) -> io::Result<Vec<u8>> {
    let arrow = |c: char| {
        let lead = if application_cursor { "\x1bO" } else { "\x1b[" };
        format!("{lead}{c}").into_bytes()
    };
    Ok(match key {
        "enter" => b"\r".to_vec(),
        "esc" => b"\x1b".to_vec(),
        "tab" => b"\t".to_vec(),
        "shift-tab" => b"\x1b[Z".to_vec(),
        "shift-left" => b"\x1b[1;2D".to_vec(),
        "shift-right" => b"\x1b[1;2C".to_vec(),
        "backspace" => b"\x7f".to_vec(),
        "space" => b" ".to_vec(),
        "up" => arrow('A'),
        "down" => arrow('B'),
        "right" => arrow('C'),
        "left" => arrow('D'),
        "home" => b"\x1b[H".to_vec(),
        "end" => b"\x1b[F".to_vec(),
        "page-up" => b"\x1b[5~".to_vec(),
        "page-down" => b"\x1b[6~".to_vec(),
        "delete" => b"\x1b[3~".to_vec(),
        _ => match (key.strip_prefix("ctrl-"), key.chars().count()) {
            (Some(c), _) if c.len() == 1 && c.as_bytes()[0].is_ascii_alphabetic() => {
                vec![c.as_bytes()[0].to_ascii_lowercase() & 0x1f]
            }
            (None, 1) if !key.chars().next().is_some_and(char::is_control) => {
                key.as_bytes().to_vec()
            }
            _ => return Err(io::Error::other(t!("不认识的按键 {key}", key))),
        },
    })
}
pub(in crate::host) fn send_keys(shared: &Shared, id: &str, keys: &[String]) -> io::Result<()> {
    send_keys_for(shared, id, keys, None)
}

pub(super) fn send_keys_for(
    shared: &Shared,
    id: &str,
    keys: &[String],
    target: Option<&ControlTarget>,
) -> io::Result<()> {
    let started = Instant::now();
    if keys.is_empty() || keys.len() > 64 {
        return Err(io::Error::other(t!("一次发 1 到 64 个按键")));
    }
    let terminal = {
        let host = lock(shared)?;
        if let Some(target) = target {
            agent_control::session(&host.workspace, id, target)?;
        }
        host.terminals
            .get(id)
            .cloned()
            .ok_or_else(|| io::Error::other("terminal not found"))?
    };
    let (input, bytes) = {
        let mut live = lock(&terminal)?;
        if live.exited {
            return Err(io::Error::other("terminal has exited"));
        }
        let application_cursor = live
            .vt
            .terminal()
            .mode(fibo_core::terminal::libghostty_vt::terminal::Mode::DECCKM)
            .unwrap_or(false);
        // All or nothing: a typo in the last key sends none of them.
        let bytes = keys
            .iter()
            .map(|k| key_bytes(k, application_cursor))
            .collect::<io::Result<Vec<_>>>()?
            .concat();
        live.input_at = Some(Instant::now());
        (live.input.clone(), bytes)
    };
    agent_control::write(shared, &input, id, target, bytes)?;
    typed_control(
        shared,
        id,
        keys.iter().any(|k| k == "enter"),
        target,
        started,
    )
}
/// Raw input from another desktop's pane, written as it came.
pub(in crate::host) fn type_input(shared: &Shared, id: &str, bytes: &[u8]) -> io::Result<()> {
    let started = Instant::now();
    if bytes.is_empty() || bytes.len() > 64 << 10 {
        return Err(io::Error::other(t!("一次发 1 字节到 64 KiB")));
    }
    let terminal = lock(shared)?
        .terminals
        .get(id)
        .cloned()
        .ok_or_else(|| io::Error::other("terminal not found"))?;
    let input = {
        let mut live = lock(&terminal)?;
        if live.exited {
            return Err(io::Error::other("terminal has exited"));
        }
        live.input_at = Some(Instant::now());
        live.input.clone()
    };
    input.write(bytes)?;
    typed(shared, id, bytes.contains(&b'\r'), started)
}
/// How often the cursor is looked at again on the way to 「trust」, and how many times.
const TRUST_STEP: Duration = Duration::from_millis(400);
const TRUST_STEPS: usize = 6;

/// Re-read the same startup prompt at the head of the writer queue before
/// each key. An arrow on a trust picker may be swallowed. Enter is permitted
/// only when the fresh screen actually shows the cursor on Yes.
pub(in crate::host) fn answer_first(
    shared: &Shared,
    id: &str,
    instance: Option<String>,
    answer: FirstAnswer,
) -> io::Result<()> {
    let terminal = lock(shared)?
        .terminals
        .get(id)
        .cloned()
        .ok_or_else(|| io::Error::other("terminal not found"))?;
    let input = lock(&terminal)?.input.clone();
    for _ in 0..TRUST_STEPS {
        let weak = Arc::downgrade(shared);
        let terminal = terminal.clone();
        let name = id.to_owned();
        let instance = instance.clone();
        let answer = answer.clone();
        let (progress, pressed) = std::sync::mpsc::channel();
        input.write_from(move || {
            let shared = weak.upgrade().ok_or_else(approval::gone)?;
            let host = lock(&shared)?;
            let id = name.as_str();
            if !host
                .terminals
                .get(id)
                .is_some_and(|t| Arc::ptr_eq(t, &terminal))
            {
                return Err(approval::gone());
            }
            let mut live = lock(&terminal)?;
            if live.exited {
                return Err(io::Error::other("terminal has exited"));
            }
            let tail = live.vt.tail_text(usize::from(live.rows))?;
            let (bytes, done) = match answer {
                FirstAnswer::Update { update } => {
                    let stale = || io::Error::other(t!("它已经不在问要不要更新了"));
                    let shown = crate::screen_ask::update_screen(&tail).ok_or_else(stale)?;
                    if host.workspace.current_agent(id).is_some()
                        || crate::screen_ask::trust_screen(&tail).is_some()
                        || instance.is_some_and(|key| {
                            !host.recognition.terminal_update.get(id).is_some_and(|p| {
                                p.instance == key
                                    && p.agent == shown.agent
                                    && p.question == shown.question
                            })
                        })
                    {
                        return Err(stale());
                    }
                    (vec![if update { b'1' } else { 0x1b }], true)
                }
                FirstAnswer::SkipHooks => {
                    let stale = || io::Error::other(t!("它已经不在问 hook 的事了"));
                    let shown = crate::screen_ask::hooks_screen(&tail).ok_or_else(stale)?;
                    if instance.is_some_and(|key| {
                        !host.recognition.terminal_hooks.get(id).is_some_and(|p| {
                            p.instance == key
                                && p.agent == shown.agent
                                && p.question == shown.question
                        })
                    }) {
                        return Err(stale());
                    }
                    (vec![0x1b], true)
                }
                FirstAnswer::Trust { folder, trust } => {
                    let seen = crate::screen_ask::trust_screen(&tail)
                        .filter(|s| s.folder == folder)
                        .filter(|s| {
                            instance.is_none_or(|key| {
                                host.recognition.terminal_trust.get(id).is_some_and(|p| {
                                    p.instance == key
                                        && p.agent == s.agent
                                        && p.question == s.question
                                        && p.folder == s.folder
                                })
                            })
                        })
                        .ok_or_else(|| {
                            io::Error::other(t!("画面上已经没有这个信任提示了，可能已经答过"))
                        })?;
                    match (trust, seen.on_yes) {
                        (false, _) => (vec![0x1b], true),
                        (true, true) => (vec![b'\r'], true),
                        (true, false) => {
                            let cursor = live
                                .vt
                                .terminal()
                                .mode(fibo_core::terminal::libghostty_vt::terminal::Mode::DECCKM)
                                .unwrap_or(false);
                            (key_bytes(seen.toward_yes, cursor)?, false)
                        }
                    }
                }
            };
            live.input_at = Some(Instant::now());
            let _ = progress.send(done);
            Ok(bytes)
        })?;
        if pressed.recv().map_err(io::Error::other)? {
            return Ok(());
        }
        thread::sleep(TRUST_STEP);
    }
    Err(io::Error::other(t!(
        "光标没有移到「信任」那一项，没有按回车，请打开终端处理"
    )))
}

/// The write succeeded. If the terminal has since rebound, leave the new
/// conversation's question and the terminal's submission history alone.
fn record_session_input(shared: &Shared, id: &str, session: &str, entered: bool, started: Instant) {
    let result = lock(shared).and_then(|mut host| {
        if check_session(&host.workspace, id, Some(session)).is_ok() {
            host.answer_screen_wait(id, started)?;
            if entered {
                note_submission(&mut host, id);
            }
        }
        Ok(())
    });
    if let Err(error) = result {
        // A bookkeeping failure cannot undo bytes already written.
        log::warn!("terminal {id}: recording sent chat input: {error}");
    }
}

/// Same as typing in the app: the prompt on screen is no longer waiting on the user, and
/// Enter submits.
fn typed(shared: &Shared, id: &str, entered: bool, started: Instant) -> io::Result<()> {
    typed_control(shared, id, entered, None, started)
}

fn typed_control(
    shared: &Shared,
    id: &str,
    entered: bool,
    target: Option<&ControlTarget>,
    started: Instant,
) -> io::Result<()> {
    {
        let mut host = lock(shared)?;
        if let Some(target) = target {
            agent_control::session(&host.workspace, id, target)?;
        }
        host.answer_screen_wait(id, started)?;
    }
    if entered {
        record_submission(shared, id)?;
    }
    Ok(())
}

#[cfg(test)]
mod session_tests {
    use super::*;
    use crate::host::tests::session;

    #[test]
    fn a_written_message_leaves_a_replacement_sessions_wait_and_submit_history_alone() {
        let (mut host, root) = crate::host::tests::fixture();
        host.workspace.agent_sessions = vec![
            session("original", 1, Some("t"), false).into(),
            session("replacement", 2, Some("t"), true).into(),
        ];
        let waiting = crate::screen_rules::explain(
            crate::screen_rules::bundled(Agent::Claude),
            "Do you want to continue?\n❯ 1. Yes\n  2. No",
        );
        assert!(waiting.waiting());
        host.screen_waits.insert("t".into(), waiting);
        let shared = Arc::new(Mutex::new(host));

        // The original received the bytes, then this terminal was rebound before
        // the sender got its receipt and tried to record the answer.
        record_session_input(&shared, "t", "original", false, Instant::now());
        record_session_input(&shared, "t", "original", true, Instant::now());
        {
            let host = lock(&shared).unwrap();
            assert!(
                host.screen_waits
                    .get("t")
                    .is_some_and(|wait| wait.waiting()),
                "the replacement session still has a question"
            );
            assert!(!host.screen_answered.contains_key("t"));
            assert!(!host.submits.contains_key("t"));
        }

        record_session_input(&shared, "t", "replacement", true, Instant::now());
        {
            let host = lock(&shared).unwrap();
            assert!(!host.screen_waits.contains_key("t"));
            assert!(host.screen_answered.contains_key("t"));
            assert_eq!(host.submits["t"].len(), 1);
            assert!(!host.input_probes.contains("t"));
        }
        drop(shared);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn chat_identity_tracks_the_current_conversation_not_the_terminal() {
        let mut workspace = Workspace {
            agent_sessions: vec![session("a", 1, Some("t"), true).into()],
            ..Default::default()
        };
        assert!(check_session(&workspace, "t", Some("a")).is_ok());
        assert!(check_session(&workspace, "other", Some("a")).is_err());
        workspace.agent_sessions[0].current = false;
        workspace
            .agent_sessions
            .push(session("b", 2, Some("t"), true).into());
        assert!(check_session(&workspace, "t", Some("a")).is_err());
        assert!(check_session(&workspace, "t", Some("b")).is_ok());
        workspace.agent_sessions[1].current = false;
        assert!(check_session(&workspace, "t", Some("b")).is_err());
        assert!(check_session(&workspace, "t", Some("")).is_err());
        assert!(check_session(&workspace, "t", None).is_ok());
    }
}

#[cfg(all(test, unix))]
mod report_tests;
