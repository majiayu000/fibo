use super::*;

fn cli(h: &Host, args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_fibo"))
        .args(args)
        // `--skill session` takes no flags: it finds the host the way a hook does.
        .env("MOORING_RUNTIME", &h.root)
        .env_remove("MOORING_TERMINAL")
        .env_remove("CODEX_THREAD_ID")
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// A todo meant for a later day: the day is kept apart from its words, comes first in
/// `list` once due, and a conversation starting in a Fibo terminal is told about it.
#[test]
fn a_due_todo_heads_the_list_and_is_told_at_session_start() {
    let h = Host::start();
    h.setup();
    let (ok, told, err) = cli(&h, &["--skill", "session"]);
    assert!(ok, "{err}");
    assert!(!told.contains("到期"), "nothing due, nothing said: {told}");

    let (ok, _, err) = cli(&h, &["todo", "add", "复看提问卡片", "--due", "下周"]);
    assert!(!ok && err.contains("2026-12-30"), "{err}");
    assert!(h.workspace().tasks.is_empty(), "a bad day writes nothing");

    let (ok, later, err) = cli(
        &h,
        &["todo", "add", "上线一周后复看", "--due", "2999-01-01"],
    );
    assert!(ok, "{err}");
    let (ok, overdue, err) = cli(&h, &["todo", "add", "复盘两周试用", "--due", "2001-01-02"]);
    assert!(ok, "{err}");
    let (later, overdue) = (later.trim().to_owned(), overdue.trim().to_owned());
    let w = h.workspace();
    let full = |short: &str| w.tasks.iter().find(|t| t.id.starts_with(short)).unwrap();
    assert_eq!(
        full(&overdue).title,
        "复盘两周试用",
        "the day stays out of the title"
    );
    assert_eq!(w.task_due(&full(&overdue).id), Some("2001-01-02"));
    assert_eq!(w.task_due(&full(&later).id), Some("2999-01-01"));

    let (ok, list, err) = cli(&h, &["todo", "list"]);
    assert!(ok, "{err}");
    let rows: Vec<&str> = list.lines().skip(1).collect();
    assert!(
        rows[0].ends_with(&overdue) && rows[0].contains("已到期"),
        "{list}"
    );
    assert!(list.lines().next().unwrap().contains("到期 1"), "{list}");

    let (ok, told, err) = cli(&h, &["--skill", "session"]);
    assert!(ok, "{err}");
    assert!(told.starts_with("你在 Fibo 终端里"), "{told}");
    assert!(
        told.contains("复盘两周试用") && told.contains(&overdue),
        "{told}"
    );
    assert!(!told.contains("上线一周后复看"), "not due yet: {told}");

    // Only moving the day writes no note, so a todo not started stays not started.
    let (ok, _, err) = cli(
        &h,
        &["todo", "note", "--task", &later, "--due", "2998-12-31"],
    );
    assert!(ok, "{err}");
    let w = h.workspace();
    let later_id = &w
        .tasks
        .iter()
        .find(|t| t.id.starts_with(&later))
        .unwrap()
        .id;
    assert_eq!(w.task_due(later_id), Some("2998-12-31"));
    assert!(w.task_logs[later_id].notes.is_empty(), "no note written");
    let (_, shown, _) = cli(&h, &["todo", "show", "--task", &later, "--json"]);
    assert!(shown.contains("\"state\": \"未开始\""), "{shown}");
    let (ok, _, err) = cli(
        &h,
        &[
            "todo",
            "note",
            "--task",
            &later,
            "--due",
            "2998-12-30",
            "--done",
        ],
    );
    assert!(!ok, "done still needs evidence");
    assert!(err.contains("文字"), "{err}");
    assert_eq!(
        h.workspace().task_due(later_id),
        Some("2998-12-31"),
        "refused before sending"
    );
    let (ok, _, err) = cli(&h, &["todo", "note", "--task", &later]);
    assert!(
        !ok && err.contains("文字"),
        "no text and no day says nothing: {err}"
    );

    // Moving the day with text writes it as a note too, and `none` clears it.
    let (ok, _, err) = cli(
        &h,
        &[
            "todo",
            "note",
            "改到下个月",
            "--task",
            &overdue,
            "--due",
            "none",
        ],
    );
    assert!(ok, "{err}");
    let (ok, shown, err) = cli(&h, &["todo", "show", "--task", &overdue, "--json"]);
    assert!(ok, "{err}");
    let shown: serde_json::Value = serde_json::from_str(&shown).unwrap();
    assert_eq!(shown["due"], serde_json::Value::Null);
    assert_eq!(shown["notes"][0]["text"], "改到下个月");
    let (_, told, _) = cli(&h, &["--skill", "session"]);
    assert!(!told.contains("到期"), "{told}");
}

/// No host to ask: the session start still says what it always said, and succeeds.
#[test]
fn session_start_without_a_host_says_the_usual_words() {
    let h = Host::start();
    let out = Command::new(env!("CARGO_BIN_EXE_fibo"))
        .args(["--skill", "session"])
        .env("MOORING_RUNTIME", h.root.join("nothing-here"))
        .output()
        .unwrap();
    assert!(out.status.success());
    let told = String::from_utf8_lossy(&out.stdout);
    assert!(
        told.starts_with("你在 Fibo 终端里") && !told.contains("到期"),
        "{told}"
    );
}
