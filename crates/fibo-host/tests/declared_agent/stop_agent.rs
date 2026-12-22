//! Stop Agent ends the CLI, and the host says so only once it has ended.
use super::*;
#[path = "../support/running.rs"]
mod running;
use running::running;

/// A process that does nothing, reaping included, until this is dropped.
struct Paused(i32);
impl Paused {
    fn new(pid: i32) -> Self {
        // SAFETY: a signal to a process this test started.
        assert_eq!(unsafe { libc::kill(pid, libc::SIGSTOP) }, 0);
        Self(pid)
    }
}
impl Drop for Paused {
    fn drop(&mut self) {
        // SAFETY: as above; its parent, the host, has not been told to end it.
        unsafe { libc::kill(self.0, libc::SIGCONT) };
    }
}

#[test]
fn a_declared_cli_binds_its_transcript_and_stop_agent_ends_only_it() {
    let h = Host::start(declaration(true));
    let log = h.root.join("logs/fake/one.jsonl");
    let row =
        serde_json::json!({"sid":"fake-1","cwd":"/tmp","role":"user","content":"整理一下发布说明"});
    let pid_file = h.root.join("cli-pid");
    // The CLI holds its transcript open, as a real one does while it runs.
    h.run_cli(
        "pane",
        &format!(
            "exec 3>>{}; echo {} >&3; echo $$ > {}; read -r line",
            shell_quote(&log.to_string_lossy()),
            shell_quote(&row.to_string()),
            shell_quote(&pid_file.to_string_lossy())
        ),
    );
    h.wait(
        "the declared CLI's transcript never bound to its terminal",
        |h| {
            h.workspace()
                .current_agent("pane")
                .is_some_and(|s| s.runtime.key() == "fake" && s.cli_session_id == "fake-1")
        },
    );
    let w = h.workspace();
    let session = w.current_agent("pane").unwrap();
    assert_eq!(w.content[&session.id].title, "整理一下发布说明");

    let pid: i32 = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // Linux: its shell cannot reap it until resumed, so what the host says next it says of a CLI
    // that has ended and still has its pid: always, not only when the shell is late. (A shell
    // macOS pauses in wait(2) still reaps.)
    let shell = Paused::new(w.terminals[0].pid.unwrap() as i32);
    h.call(Request::StopRun(w.agent_run("pane").unwrap()))
        .unwrap();
    h.wait("Stop Agent did not end the declared CLI", |h| {
        h.workspace().current_agent("pane").is_none()
    });
    assert!(!running(pid), "the CLI is still alive");
    drop(shell);
    h.wait("the shell never reaped its CLI", |_| {
        !fibo_platform::process::exists(pid)
    });
    let w = h.workspace();
    assert_eq!(
        w.terminals[0].state,
        ProcessState::Running,
        "the shell stays"
    );
    // Stored under its declared id, and read back as the same Agent.
    let db = rusqlite::Connection::open(h.root.join("workbench.sqlite")).unwrap();
    let runtime: String = db
        .query_row("SELECT runtime FROM agent_sessions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(runtime, "fake");
}
