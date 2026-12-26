//! macOS developer install. Pass the running bundle and a separately signed local build.
//! cargo run -p fibo-core --example install_local -- ~/Applications/Fibo.app target/bundle/Fibo.app
use fibo_core::{
    legacy,
    protocol::{self, Build, CONTROL, MAJOR, Reply, Request},
    update::{self, Failure, RunningTerminals, System, Tools, Version},
};
use std::{
    error::Error,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

// Use the same connection for the host identity and the PTYs it actually owns.
fn snapshot(root: &Path) -> Result<(Build, RunningTerminals)> {
    let mut stream = fibo_platform::local::Stream::connect(root.join("workbench.sock"))?;
    stream.set_read_timeout(Some(fibo_core::delivery::ATTEMPT_TIMEOUT))?;
    stream.set_write_timeout(Some(fibo_core::delivery::ATTEMPT_TIMEOUT))?;
    protocol::send_client_hello(&mut stream)?;
    let Reply::Hello {
        major: MAJOR,
        build,
        ..
    } = protocol::receive(&mut stream)?
    else {
        return Err("Cannot identify the running Fibo host".into());
    };
    protocol::send(&mut stream, CONTROL, &Request::Workspace)?;
    match protocol::receive_reply(&mut stream)? {
        Reply::Workspace(w) => Ok((build, RunningTerminals::from_workspace(&w)?)),
        Reply::Error(e) => Err(e.into()),
        _ => Err("Cannot read running terminals".into()),
    }
}

fn stage_and_swap(
    root: &Path,
    live: &Path,
    demo: &Path,
    staged: &Path,
    gui_pid: i32,
) -> Result<(Build, RunningTerminals, String)> {
    if !fibo_platform::app_bundle::same_owner(live, staged.parent().unwrap())? {
        return Err("The installed bundle belongs to another user".into());
    }
    let tools = System { allow_http: false };
    tools.verify_signature(live)?;
    let version = Version::parse(&tools.bundle_info(demo)?.version).ok_or("Invalid version")?;
    let copied = Command::new("/usr/bin/ditto")
        .args([demo, staged])
        .status()?;
    if !copied.success() {
        return Err("Could not stage the demo".into());
    }
    let next = Build::digest(&staged.join("Contents/MacOS/fibo")).ok_or("No new host binary")?;
    update::swap_staged(live, staged, &version, true, &tools, || {
        let (old, before) = snapshot(root).map_err(|e| Failure::Verify(e.to_string()))?;
        let binary = live.join("Contents/MacOS/fibo");
        if Path::new(&old.binary) != binary || old.stale(&binary) {
            return Err(Failure::Verify(
                "The local host does not match the installed bundle".into(),
            ));
        }
        if old.digest != next && !old.handoff {
            return Err(Failure::Verify(
                "This host cannot hand off its terminals".into(),
            ));
        }
        if !fibo_platform::process::exists(gui_pid) {
            return Err(Failure::Verify(
                "The original window process has exited".into(),
            ));
        }
        Ok((old, before, next))
    })
    .map_err(|e| e.message().into())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [installed, demo] = args.as_slice() else {
        return Err("usage: install_local RUNNING.app DEMO.app".into());
    };
    if !update::SUPPORTED || update::INSTALLER {
        return Err("Only for macOS bundles".into());
    }
    let installed = Path::new(installed);
    if installed.is_symlink() || update::homebrew_managed(installed, &update::brew_prefixes()) {
        return Err("Refusing to replace a symlink or Homebrew installation".into());
    }
    let live = installed.canonicalize()?;
    let demo = Path::new(demo).canonicalize()?;
    if live.starts_with(&demo) || demo.starts_with(&live) {
        return Err("Stage the demo separately from the running bundle".into());
    }
    let home = fibo_platform::dirs::home().ok_or("HOME unavailable")?;
    let root = legacy::runtime_dir(&home);
    let backup = live
        .parent()
        .ok_or("No parent")?
        .join(".fibo-backups")
        .join(uuid::Uuid::new_v4().to_string());
    let mut gui = Command::new("/usr/bin/swift")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scripts/relaunch-local-macos.swift"
        ))
        .arg(&live)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut out = BufReader::new(gui.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line)?;
    let old_gui: i32 = line
        .trim()
        .parse()
        .map_err(|_| "Could not identify the running app")?;
    fibo_platform::fs::create_private_dir(&backup)?;
    let staged = backup.join("Fibo.app");
    let (old, before, next) = match stage_and_swap(&root, &live, &demo, &staged, old_gui) {
        Ok(result) => result,
        Err(e) => {
            // EOF cancels the helper. Only this attempt's uninstalled copy is removed.
            drop(gui.stdin.take());
            let _ = gui.wait();
            if let Err(cleanup) = std::fs::remove_dir_all(&backup) {
                eprintln!("Could not remove {}: {cleanup}", backup.display());
            }
            return Err(e);
        }
    };
    // After exchange, never perform a second automatic quit or rollback. The old
    // copy is intact at this path even if relaunch or verification fails.
    eprintln!("Backup: {}", staged.display());
    gui.stdin.take().unwrap().write_all(b"relaunch\n")?;
    if !gui.wait()?.success() {
        return Err("The bundle was replaced but the app did not relaunch".into());
    }
    line.clear();
    out.read_line(&mut line)?;
    let new_gui: i32 = line.trim().parse()?;
    let until = Instant::now() + Duration::from_secs(25);
    loop {
        if !fibo_platform::process::exists(new_gui) {
            return Err("The new Fibo window process exited".into());
        }
        if let Ok((serving, after)) = snapshot(&root)
            && serving.digest == next
        {
            let count = before.verify(&after)?;
            println!(
                "GUI {old_gui} -> {new_gui}, host {} -> {}, {count} original terminal IDs and PIDs verified",
                old.pid, serving.pid
            );
            return Ok(());
        }
        if Instant::now() >= until {
            return Err("The updated host did not become ready".into());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}
