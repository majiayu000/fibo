//! What a running turn says it is doing while one command runs for minutes.
use super::*;

fn claude(p: &mut Parser, n: u64, v: Value) {
    let source = Source {
        path: "fixture".into(),
        inode: 1,
        offset: n * 1024,
    };
    p.add(Agent::Claude, &serde_json::to_vec(&v).unwrap(), source);
}
fn bash(p: &mut Parser, n: u64, id: &str, command: &str, at: &str) {
    claude(
        p,
        n,
        json!({"type":"assistant","timestamp":at,"message":{"model":"claude","content":[{"type":"tool_use","id":id,"name":"Bash","input":{"command":command}}]}}),
    );
}
fn done(p: &mut Parser, n: u64, id: &str, at: &str) {
    claude(
        p,
        n,
        json!({"type":"user","timestamp":at,"message":{"content":[{"type":"tool_result","tool_use_id":id,"content":"ok"}]}}),
    );
}

#[test]
fn a_long_command_names_itself_while_it_runs_not_the_one_before() {
    let mut p = Parser::default();
    claude(
        &mut p,
        0,
        json!({"type":"user","timestamp":"2026-11-11T22:06:00Z","message":{"content":"run ls, then ping"}}),
    );
    bash(&mut p, 1, "a", "ls", "2026-11-11T22:06:01Z");
    done(&mut p, 2, "a", "2026-11-11T22:06:02Z");
    assert_eq!(p.card.doing().as_deref(), Some("运行 ls"));
    bash(
        &mut p,
        3,
        "b",
        "ping -c 60 127.0.0.1",
        "2026-11-11T22:06:03Z",
    );
    // Seen on the phone 2026-11-11: fifty seconds into the ping it still said 「正在运行 ls」.
    assert_eq!(p.card.doing().as_deref(), Some("运行 ping -c 60 127.0.0.1"));
    done(&mut p, 4, "b", "2026-11-11T22:07:03Z");
    assert_eq!(p.card.running_command, None);
    assert_eq!(p.card.doing().as_deref(), Some("运行 ping -c 60 127.0.0.1"));
}

#[test]
fn running_board_progress_expires_even_on_a_same_second_restart() {
    let mut p = Parser::default();
    let source = Source::default();
    p.phase(Turn::Running, "first", 1, &source);
    p.message(false, "checking".into(), 2, &source, false);
    assert_eq!(p.card.turn_progress().as_deref(), Some("checking"));
    p.phase(Turn::Running, "next", 2, &source);
    assert_eq!(p.card.turn_progress(), None);
    p.message(false, "testing".into(), 3, &source, false);
    p.message(true, "new request".into(), 3, &source, false);
    assert_eq!(p.card.turn_progress(), None);
    p.message(false, "done".into(), 4, &source, true);
    assert_eq!(p.card.turn_progress(), None);
}

/// Commands share the card's room with receipts: a dozen after a failed test pushed it out,
/// and the review card's 查看失败输出 went with it.
#[test]
fn a_failed_test_outlasts_the_commands_after_it() {
    let mut p = Parser::default();
    add(
        &mut p,
        json!({"type":"event_msg","timestamp":"2026-10-21T00:00:00Z","payload":{"type":"task_started","turn_id":"t"}}),
    );
    let mut run = |id: &str, cmd: &str, output: &str| {
        call(&mut p, id, "functions.exec_command", json!({"cmd":cmd}));
        result(&mut p, id, output);
    };
    run(
        "fail",
        "cargo test",
        "Process exited with code 101\ntest result: FAILED",
    );
    for n in 0..20 {
        run(&format!("c{n}"), "ls", "Process exited with code 0");
    }
    assert_eq!(p.card.failed_tests().count(), 1);
    assert_eq!(p.card.evidence.len(), 16);
}
