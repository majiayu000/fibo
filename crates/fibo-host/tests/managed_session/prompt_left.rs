use super::*;
use fibo_core::content::Turn;

/// Claude Code turns down an approval nobody answers after two minutes, and works on. No key
/// was pressed, and its working line then redraws faster than a screen counts as quiet, so
/// the card kept asking for an approval that was gone until the turn ended (12-29).
#[test]
fn an_approval_the_cli_gives_up_on_stops_waiting_while_its_turn_ticks_on() {
    let h = Host::start();
    h.setup();
    let logs = h.root.join("logs/claude");
    fs::create_dir_all(&logs).unwrap();
    let cli = h.root.join("claude");
    std::os::unix::fs::symlink("/bin/sh", &cli).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let row = serde_json::json!({"type":"user","sessionId":id,"uuid":"u0","cwd":"/project","entrypoint":"cli","userType":"external","timestamp":fibo_core::content::now(),"message":{"content":"Unanswered approval test"}});
    let seed = h.root.join("seed");
    fs::write(&seed, format!("{row}\n")).unwrap();
    // The CLI's own clock runs out when this file appears: nothing is typed.
    let gave_up = h.root.join("gave-up");
    let script = format!(
        "cat {seed} > {log}; printf '%s\\n' 'Bash command' '  rm -rf \"$dir\"' 'Do you want to proceed?' '❯ 1. Yes' '  2. No'; \
         while [ ! -e {gave_up} ]; do sleep 0.1; done; printf '\\033[2J\\033[H'; \
         i=0; while :; do printf '\\r\\033[2K✻ Dilly-dallying… (%ss)' $i; i=$((i+1)); sleep 0.2; done",
        seed = shell_quote(&seed.to_string_lossy()),
        log = shell_quote(&logs.join(format!("{id}.jsonl")).to_string_lossy()),
        gave_up = shell_quote(&gave_up.to_string_lossy()),
    );
    h.call(h.launch(
        "left",
        &format!(
            "exec {} -c {} fixture --session-id {}",
            shell_quote(&cli.to_string_lossy()),
            shell_quote(&script),
            id
        ),
    ))
    .unwrap();
    let turn = |w: &Workspace| {
        w.current_agent("left")
            .and_then(|s| w.content.get(&s.id))
            .map(|c| c.turn)
    };
    wait_for(&h, "the approval waits on the user", |w| {
        turn(w) == Some(Turn::Waiting)
    });
    // Still asked, however long nobody answers.
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(turn(&h.workspace()), Some(Turn::Waiting));
    fs::write(&gave_up, "").unwrap();
    wait_for(&h, "the turn runs again while its line ticks", |w| {
        turn(w) == Some(Turn::Running)
    });
    let events: Vec<_> = fs::read_to_string(h.root.join("screen-waits.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["event"].clone())
        .collect();
    assert_eq!(events, ["waiting", "ended"], "asked once, ended once");
}
