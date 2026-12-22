//! Whether a program still runs. `kill(pid, 0)`, and so `fibo_platform::process::exists`,
//! also answers yes for one that ended and waits for its parent to reap it. The host is told
//! of an exit before that, so a test that follows the host's word with `exists` fails
//! whenever the parent is a moment late.
use std::process::Command;

/// False once the program has ended, reaped or not.
pub fn running(pid: i32) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    assert!(
        !state.is_empty() || !fibo_platform::process::exists(pid),
        "ps says nothing of {pid}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    // Z: ended, not reaped. X: being reaped. E: macOS's for one on its way out.
    !state.is_empty() && !state.contains(['Z', 'E', 'X'])
}
