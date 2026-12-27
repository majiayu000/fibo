//! Waits for pasted pictures to become attachments before the words go in. An Agent reads a
//! pasted image path off the disk and only then draws `[Image #N]` in its prompt; Enter that
//! arrives first submits the words alone, and the picture lands in the next, empty prompt
//! (11-19: one send in two lost its picture with the machine at load 90–150).
//!
//! Claude Code numbers a conversation's pictures upward; Codex starts at `[Image #1]` in every
//! prompt. A new picture shows as a higher number or as one more mark on the screen.
use super::*;
use typing::{check_session, send_message, turn_submit, write_message_checked, MessageTarget};

const WAIT: Duration = Duration::from_secs(5);
const EVERY: Duration = Duration::from_millis(100);
const ROWS: usize = 200;

/// The attachment check and each later write refer to the same PTY and conversation.
#[derive(Clone)]
pub(super) struct Target {
    live: LiveTerminal,
    pub(super) control: Option<ControlTarget>,
    strict: bool,
    /// The input count of the review a reply answers: see `say::still_waits`.
    pub(super) review: Option<u64>,
    /// Typed while its user is not there: see `say::left_alone`.
    pub(super) unattended: bool,
    /// Check the input box before pasting the first attachment.
    pub(super) draft: typing::draft::Check,
}

impl Target {
    fn capture(shared: &Shared, id: &str, session: Option<&str>) -> io::Result<Self> {
        let host = lock(shared)?;
        check_session(&host.workspace, id, session)?;
        let control = host.workspace.current_agent(id).map(|s| ControlTarget {
            session: s.id.clone(),
            turn: host
                .workspace
                .current_turn(&s.id)
                .unwrap_or_default()
                .to_owned(),
        });
        let strict = control.is_some() || host.recognition.terminal_agents.contains_key(id);
        let live = host
            .terminals
            .get(id)
            .cloned()
            .ok_or_else(|| io::Error::other("terminal not found"))?;
        Ok(Self {
            live,
            control,
            strict,
            review: None,
            unattended: false,
            draft: typing::draft::Check::Direct,
        })
    }

    /// The turn a client saw, on the terminal that shows it now.
    pub(super) fn of(host: &Host, id: &str, target: &ControlTarget) -> io::Result<Self> {
        agent_control::session(&host.workspace, id, target)?;
        let live = (host.terminals.get(id).cloned())
            .ok_or_else(|| io::Error::other("terminal not found"))?;
        Ok(Self {
            live,
            control: Some(target.clone()),
            strict: true,
            review: None,
            unattended: false,
            draft: typing::draft::Check::Direct,
        })
    }

    fn check_session(&self, host: &Host, id: &str) -> io::Result<()> {
        if let Some(target) = &self.control {
            agent_control::session(&host.workspace, id, target)?;
        } else if host.workspace.current_agent(id).is_some() {
            return Err(io::Error::other(t!(
                "终端中的对话或轮次已变，请看一下再操作"
            )));
        }
        Ok(())
    }

    pub(super) fn check(&self, host: &Host, id: &str) -> io::Result<()> {
        self.check_session(host, id)?;
        if !host
            .terminals
            .get(id)
            .is_some_and(|live| Arc::ptr_eq(live, &self.live))
        {
            return Err(io::Error::other("terminal has changed"));
        }
        Ok(())
    }

    pub(super) fn write(
        &self,
        shared: &Shared,
        id: &str,
        bytes: impl Into<Vec<u8>>,
        pasting: bool,
    ) -> io::Result<()> {
        let target = self.clone();
        write_message_checked(shared, &self.live, id, bytes, pasting, move |host, id| {
            target.check_session(host, id)?;
            if pasting {
                target.draft.at_writer(host, id)?;
            }
            if let Some(seen) = target.control.as_ref().filter(|_| target.unattended) {
                typing::say::left_alone(host, id, seen, pasting)?;
            }
            match (&target.control, target.review) {
                (Some(seen), Some(input)) => {
                    typing::say::still_waits(host, id, seen, pasting.then_some(input))
                }
                _ => Ok(()),
            }
        })
    }

    fn on_screen(&self, shared: &Shared, id: &str) -> io::Result<Shown> {
        let host = lock(shared)?;
        self.check(&host, id)?;
        Ok(shown(&lock(&self.live)?.vt.tail_text(ROWS)?))
    }
}

pub(super) fn send(
    shared: &Shared,
    input: &PictureInput,
    draft: typing::draft::Check,
) -> io::Result<()> {
    let id = &input.id;
    let ready = || -> io::Result<_> {
        crate::pictures::check_files(&input.images)?;
        let mut target = Target::capture(shared, id, input.session.as_deref())?;
        target.draft = draft;
        let submit = match input.steer {
            Some(steer) => Some(turn_submit(shared, id, &input.text, steer)?),
            None => input.submit.then_some(b"\r".as_slice()),
        };
        let seen = match target.on_screen(shared, id) {
            Ok(shown) => Some(shown),
            Err(error) if target.strict => return Err(error),
            Err(_) => None,
        };
        Ok((target, submit, seen))
    };
    // No path is pasted before this: refused here, the same request can still be sent.
    let (mut target, submit, mut seen) = ready().map_err(typing::not_typed)?;
    let deadline = Instant::now() + WAIT;
    for (index, path) in input.images.iter().enumerate() {
        if let Err(error) = send_message(shared, id, path, None, MessageTarget::Pictures(&target)) {
            if index == 0 && typing::not_typed_error(&error) {
                return Err(error);
            }
            return Err(check_terminal(error));
        }
        // The box now holds this message's own pictures.
        target.draft = typing::draft::Check::Direct;
        if let Some(before) = seen.filter(|_| target.strict) {
            // A first attachment might be numbered #17 with no earlier marker in view.
            // Each path has to cause a new marker, however its number changed.
            seen = Some(
                until_shown(shared, id, &target, before, 1, deadline)
                    .map_err(check_terminal)?
                    .ok_or_else(|| check_terminal(t!("未确认全部图片已加载，未提交文字")))?,
            );
        }
    }
    // Raw shell input still pastes paths, which never turn into attachment markers.
    // Preserve the best-effort wait used by CLIs the host has not recognized.
    if let Some(before) = seen.filter(|_| !target.strict) {
        until_shown(shared, id, &target, before, input.images.len(), deadline)
            .map_err(check_terminal)?;
    }
    send_message(
        shared,
        id,
        &input.text,
        submit,
        MessageTarget::Pictures(&target),
    )
    .map_err(check_terminal)
}

pub(super) fn check_terminal(why: impl std::fmt::Display) -> io::Error {
    io::Error::other(t!(
        "图片消息没有完成（{why}）。终端可能留有附件或文字，请先打开终端检查",
        why
    ))
}

/// The pictures a screen shows: the highest `[Image #N]` (0 for none) and how many marks.
/// Old rows leave the top first, so the newest number stays in view while it scrolls.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Shown {
    newest: u32,
    marks: usize,
}

impl Shown {
    /// `count` more pictures than `before` showed: by number for a CLI that counts on, by
    /// marks for one that starts again at #1 in each prompt.
    fn has_more_than(self, before: Shown, count: usize) -> bool {
        self.newest.saturating_sub(before.newest) >= count as u32
            || self.marks >= before.marks + count
    }
}

fn shown(screen: &str) -> Shown {
    let numbers: Vec<u32> = screen
        .split("[Image ")
        .skip(1)
        .filter_map(|rest| {
            let rest = rest.strip_prefix('#').unwrap_or(rest);
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            rest[digits.len()..]
                .starts_with(']')
                .then(|| digits.parse().ok())
                .flatten()
        })
        .collect();
    Shown {
        newest: numbers.iter().copied().max().unwrap_or(0),
        marks: numbers.len(),
    }
}

fn until_shown(
    shared: &Shared,
    id: &str,
    target: &Target,
    before: Shown,
    count: usize,
    deadline: Instant,
) -> io::Result<Option<Shown>> {
    loop {
        let shown = target.on_screen(shared, id)?;
        if shown.has_more_than(before, count) {
            return Ok(Some(shown));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        thread::sleep(EVERY);
    }
}

#[cfg(test)]
mod tests {
    use super::{shown, Shown};

    #[test]
    fn a_screen_shows_its_highest_picture_and_how_many_marks() {
        assert_eq!(
            shown("no pictures here"),
            Shown {
                newest: 0,
                marks: 0
            }
        );
        assert_eq!(
            shown("[Image #2]\n⏺ ok\n❯ [Image #3]"),
            Shown {
                newest: 3,
                marks: 2
            }
        );
        assert_eq!(
            shown("[Image #10] then [Image #9]"),
            Shown {
                newest: 10,
                marks: 2
            }
        );
        assert_eq!(
            shown("[Image #] and [Image #x] and [Image #4"),
            Shown::default()
        );
    }

    #[test]
    fn claude_counts_on_and_codex_starts_again_at_one() {
        // Claude Code: the older #1 scrolled away, the new one is #2.
        let before = shown("❯ [Image #1] look");
        assert!(shown("⏺ done\n❯ [Image #2]").has_more_than(before, 1));
        // Codex: every prompt starts again at #1, so only the count of marks grows.
        let before = shown("› [Image #1]  look\n• ok");
        assert!(!shown("› [Image #1]  look\n• ok").has_more_than(before, 1));
        assert!(shown("› [Image #1]  look\n• ok\n› [Image #1]").has_more_than(before, 1));
    }
}
