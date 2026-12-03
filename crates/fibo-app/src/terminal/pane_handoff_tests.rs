use fibo_core::terminal::agent_input_ready;
#[test]
fn onboarding_and_nonfirst_choices_do_not_receive_task_text() {
    // Real Claude 2.1.302 onboarding has no numeric options, and its preview
    // can put the selected row more than twenty lines above the bottom.
    let theme = format!(
        "Welcome to Claude Code\nChoose the text style that looks best with your terminal\n❯ ✔ Dark mode\n  Light mode\n{}",
        "preview row\n".repeat(25)
    );
    assert!(!agent_input_ready(&theme));
    assert!(!agent_input_ready(
        "Choose the text style that looks best with your terminal\n  ✔ Dark mode\n❯ Light mode"
    ));
    assert!(!agent_input_ready(
        "Sign in\n  1. With ChatGPT\n> 2. With Device Code\n  3. API key"
    ));
    assert!(!agent_input_ready("Allow this command?\n› 3. No, cancel"));
    assert!(agent_input_ready("› 写一个测试\n? for shortcuts"));
    assert!(agent_input_ready(&format!("{theme}\n❯ \n? for shortcuts")));
    assert!(agent_input_ready(
        "› 2. Cancel\n\n› Ask Codex to do anything"
    ));
}
#[test]
fn bracketed_paste_pages_without_an_input_prompt_are_not_ready() {
    assert!(!agent_input_ready(
        "Security notes:\n1. Claude can make mistakes.\n2. Only use code you trust.\nPress Enter to continue…"
    ));
    assert!(!agent_input_ready(
        "Welcome to Codex\n>_ OpenAI Codex\nLoading…"
    ));
    assert!(!agent_input_ready("project% "));
    assert!(agent_input_ready("❯ \n? for shortcuts"));
    assert!(!agent_input_ready(
        "Accessing workspace:\n❯ No, exit\n  Yes, I trust this folder\nEnter to confirm · Esc to cancel"
    ));
    assert!(!agent_input_ready(
        "Accessing workspace:\n  No, exit\n❯ Yes, I trust this folder\nEnter to confirm · Esc to cancel"
    ));
    assert!(agent_input_ready(
        "❯ No, exit\nEnter to confirm · Esc to cancel\n❯ \n? for shortcuts"
    ));
}
#[test]
fn a_missing_agent_command_is_reported_not_waited_on() {
    assert!(super::command_missing(
        "mac1% codex\nzsh: command not found: codex\nmac1% "
    ));
    assert!(super::command_missing(
        "$ claude\nbash: claude: command not found\n$ "
    ));
    assert!(!super::command_missing("› 写一个测试\n\n  ? for shortcuts"));
}
#[test]
fn menus_block_placement_but_the_input_box_does_not() {
    assert!(!agent_input_ready(
        "Do you trust the files in this folder?\n\n❯ 1. Yes, proceed\n  2. No, exit\n"
    ));
    assert!(!agent_input_ready(
        "│ › 1. Yes, allow Codex to work in this folder\n"
    ));
    assert!(agent_input_ready(
        "› Ask Codex to do anything\n\n  ? for shortcuts\n"
    ));
    assert!(agent_input_ready("> \n  1. plan written by the agent\n"));
}

#[cfg(feature = "visual-test")]
#[gpui::test]
fn host_started_task_waits_for_real_agent_input(cx: &mut gpui::TestAppContext) {
    use super::{Pane, Stage};
    use crate::connection::Connection;
    use fibo_core::{agent::Agent, terminal::Vt};

    let socket = std::env::temp_dir().join("fibo-handoff-started.sock");
    let (pane, cx) = cx.add_window_view(|_, cx| {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        Pane::with(Connection::unstarted(false), socket, "t", tx, rx, cx)
    });
    pane.update(cx, |p, cx| {
        let mut vt = Vt::new(80, 24).unwrap();
        vt.feed(
            b"[?2004hAccessing workspace:
> 1. Yes, allow Codex to work in this folder",
        );
        {
            let mut state = p.connection.state.lock().unwrap();
            state.writable = true;
            state.vt = Some(vt);
        }
        p.start_agent(
            "codex",
            Some("Send the original task words".into()),
            Some(Agent::Codex),
            cx,
        );
        assert!(
            p.handoff
                .as_ref()
                .is_some_and(|h| h.stage == Stage::Agent && h.released)
        );
        for _ in 0..4 {
            p.step_handoff(cx);
        }
        assert!(p.handoff.as_ref().is_some_and(|h| h.stage == Stage::Agent));
        p.connection
            .state
            .lock()
            .unwrap()
            .vt
            .as_mut()
            .unwrap()
            .feed(
                "[2J[H› Ask Codex to do anything
? for shortcuts"
                    .as_bytes(),
            );
        for _ in 0..4 {
            p.step_handoff(cx);
        }
        assert!(p.handoff.as_ref().is_some_and(|h| h.stage == Stage::Placed));
    });
}
