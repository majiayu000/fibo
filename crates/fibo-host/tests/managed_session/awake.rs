//! 等你时保持唤醒 against the real system: what `pmset` lists for this test's own hosts.
use super::*;

/// The sleep assertions the system lists for `pid`, one line each.
fn held(pid: u32) -> Vec<String> {
    let out = Command::new("/usr/bin/pmset")
        .args(["-g", "assertions"])
        .output()
        .unwrap();
    (String::from_utf8_lossy(&out.stdout).lines())
        .filter(|line| line.trim_start().starts_with(&format!("pid {pid}(")))
        .map(str::to_owned)
        .collect()
}

fn soon(what: &str, ok: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !ok() {
        assert!(Instant::now() < until, "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Off until chosen; then held for a turn that waits for you, over a takeover by exactly the
/// new host, let go when switched off and when the host is killed.
#[test]
fn a_waiting_session_keeps_this_computer_awake_once_chosen_and_never_twice() {
    if !fibo_platform::awake::SUPPORTED || !fibo_platform::terminal::CAN_HAND_OVER {
        return;
    }
    // On battery the same steps must hold nothing.
    let plugged = usize::from(fibo_platform::awake::on_external_power());
    eprintln!("on external power: {}", plugged == 1);
    let mut h = Host::start();
    h.setup();
    let logs = h.root.join("logs/claude");
    fs::create_dir_all(&logs).unwrap();
    let cli = h.root.join("claude");
    std::os::unix::fs::symlink("/bin/sh", &cli).unwrap();
    let [id] = ids::<1>();
    let now = fibo_core::content::now();
    let rows = [
        serde_json::json!({"type":"user","sessionId":id,"uuid":"u0","cwd":"/project","entrypoint":"cli","userType":"external","timestamp":now,"message":{"content":"Keep awake test"}}),
        serde_json::json!({"type":"assistant","sessionId":id,"uuid":"a0","timestamp":now,"message":{"model":"claude","stop_reason":"end_turn","content":[{"type":"text","text":"done"}]}}),
    ];
    let seed = h.root.join("seed");
    fs::write(&seed, format!("{}\n{}\n", rows[0], rows[1])).unwrap();
    let script = format!(
        "cat {} > {}; read -r end",
        shell_quote(&seed.to_string_lossy()),
        shell_quote(&logs.join(format!("{id}.jsonl")).to_string_lossy()),
    );
    let launch = h.launch(
        "waits",
        &format!(
            "exec {} -c {} fixture --session-id {id}",
            shell_quote(&cli.to_string_lossy()),
            shell_quote(&script),
        ),
    );
    h.call(Request::LaunchTab {
        launch: Box::new(launch),
        tab: Tab {
            id: "tab".into(),
            space: "s".into(),
            default_task: None,
            title: String::new(),
            layout: Some(fibo_core::layout::Layout::Leaf("waits".into())),
        },
        task_to_start: None,
    })
    .unwrap();
    wait_for(&h, "it never waited for the user", |w| {
        (w.current_agent("waits")).is_some_and(|s| w.needs_you(s, fibo_core::content::now()))
    });
    let choose = |h: &Host, value: bool| {
        h.call(Request::Edit {
            request: None,
            edit: Edit::SetSetting(Setting::KeepAwake {
                seen: !value,
                value,
            }),
        })
        .unwrap();
    };
    let says = |h: &Host| recognition(h).keep_awake.expect("supported here").held;
    let first = h.child.id();
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!((held(first), says(&h)), (vec![], None), "off by default");

    choose(&h, true);
    if plugged == 0 {
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!((held(first), says(&h)), (vec![], None), "on battery");
        return;
    }
    soon("not held", || held(first).len() == 1 && says(&h).is_some());
    let line = held(first).remove(0);
    eprintln!("{line}");
    assert!(line.contains(" PreventUserIdleSystemSleep "), "{line}");
    let kept = says(&h).unwrap();
    assert_eq!((kept.waiting, kept.scheduled), (1, 0));
    assert!(kept.until <= fibo_core::content::now() + fibo_core::awake::WAIT_FOR);

    let mut next = super::restart_binding::take_over(&mut h);
    let second = next.id();
    assert_eq!(
        held(first),
        Vec::<String>::new(),
        "the old host still holds"
    );
    soon("the new host took nothing", || held(second).len() == 1);
    eprintln!("{}", held(second)[0]);

    choose(&h, false);
    soon("held although switched off", || {
        held(second).is_empty() && says(&h).is_none()
    });
    choose(&h, true);
    soon("not held again", || held(second).len() == 1);
    next.kill().unwrap();
    next.wait().unwrap();
    soon("a killed host still holds", || held(second).is_empty());
}
