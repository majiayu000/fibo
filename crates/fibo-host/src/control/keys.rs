//! `fibo key`, and what `send` and `prompt` say when a CLI's own menu comes before any
//! conversation (update, trust this folder). Before it, both refused there and neither
//! said what would get past it: `send` said to answer first, `prompt` that no Agent ran,
//! and nothing here could press the keys the menu wants (12-02).
use super::*;
use fibo_host::{screen_ask, screen_lines, screen_rules};

/// The terminal's screen; 200 rows covers the tallest one the host allows.
fn screen(socket: &Path, id: &str) -> io::Result<String> {
    let id = id.to_owned();
    match rpc(socket, &Request::ReadScreen { id, rows: 200 })? {
        Reply::Text(text) => Ok(text),
        other => Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
}

/// Why nothing was typed into a CLI's menu that comes before any conversation, with the
/// keys that answer it; None when the screen shows no such menu.
pub(super) fn startup_menu(socket: &Path, id: &str) -> io::Result<Option<String>> {
    let tail = screen(socket, id)?;
    Ok(menu_note(&tail, id))
}

fn menu_note(tail: &str, id: &str) -> Option<String> {
    if let Some(u) = screen_ask::update_screen(tail) {
        return Some(t!(
            "{agent} 在问要不要更新，没有发送。跳过：fibo key {id} esc；更新：fibo key {id} 1（不是你开的终端，先问用户）",
            agent = u.agent.name(),
            id
        ));
    }
    if let Some(h) = screen_ask::hooks_screen(tail) {
        return Some(t!(
            "{agent} 有 hook 要审（{question}），没有发送。先不用它们、接着开始：fibo key {id} esc；信不信任由用户决定，请用户在电脑上看过再定",
            agent = h.agent.name(),
            question = h.question,
            id
        ));
    }
    // Trusting a folder is the user's call, as an approval is (`fibo --skill`).
    let trust = screen_ask::trust_screen(tail)?;
    Some(t!(
        "{agent} 在问要不要信任 {folder}，没有发送；信不信任由用户决定，请用户在窗口或手机上答",
        agent = trust.agent.name(),
        folder = trust.folder
    ))
}

/// Whether the screen asks to approve something or to trust a folder: keys typed there
/// would answer for the user, which `prompt --force` does not do either.
fn users_call(w: &Workspace, id: &str, tail: &str) -> bool {
    let rules = (w.current_agent(id).map(|s| s.runtime))
        .map_or_else(screen_rules::default_rules, screen_rules::rules);
    let menu = screen_lines::open_menu_at_bottom(tail);
    matches!(
        menu,
        Some(screen_lines::OpenMenu::Approval | screen_lines::OpenMenu::Trust)
    ) || screen_ask::trust_screen(tail).is_some()
        || screen_rules::explain(rules, tail).approval().is_some()
}

/// `key`: named keys typed into a terminal in order, as a phone presses them.
pub(super) fn key(a: Args) -> io::Result<()> {
    let w = workspace(&a.socket)?;
    let id = resolve(&w, a.arg(0, t!("终端"))?)?;
    a.arg(1, t!("按键"))?;
    let keys = a.positional[1..].to_vec();
    let tail = screen(&a.socket, &id)?;
    // Esc goes on without the hooks; every other key there may trust them.
    if screen_ask::hooks_open(&tail) && keys != ["esc"] {
        return Err(io::Error::other(t!(
            "它有 hook 要审，没有按键；这里只能按 esc（先不用它们），信任由用户在电脑上定"
        )));
    }
    if users_call(&w, &id, &tail) {
        return Err(io::Error::other(t!(
            "它在等审批或问要不要信任文件夹，没有按键；这些由用户在窗口或手机上处理"
        )));
    }
    super::handoff::past_the_user(&w, &id)?;
    expect_ok(rpc(&a.socket, &Request::SendKeys { id, keys })?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        let path = format!(
            "{}/tests/fixtures/screens/codex/{name}.txt",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn an_update_menu_names_the_keys_that_answer_it() {
        let note = menu_note(&fixture("update-real"), "t1").unwrap();
        assert!(note.contains("fibo key t1 esc"), "{note}");
        let trust = menu_note(&fixture("trust-real"), "t1").unwrap();
        assert!(
            !trust.contains("fibo key"),
            "the user trusts, not the Agent: {trust}"
        );
        assert!(menu_note("› hello\n", "t1").is_none());
        // Going on without the hooks is safe; trusting them is the user's.
        let hooks = menu_note(&fixture("hooks-real"), "t1").unwrap();
        assert!(hooks.contains("fibo key t1 esc"), "{hooks}");
        assert!(hooks.contains("4 hooks are new or changed."), "{hooks}");
    }
}
