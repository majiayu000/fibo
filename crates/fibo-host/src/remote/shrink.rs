//! A picture too large for one protocol line, made smaller for a phone to look at.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// All tries together, inside the phone's ten seconds for a request.
const WITHIN: Duration = Duration::from_secs(7);
/// First only as a JPEG, then smaller: pixels of the longer side.
const TRIES: [Option<u32>; 3] = [None, Some(2000), Some(1200)];
/// One at a time for all this machine's phones: a large picture is unpacked in memory.
static ONE: Mutex<()> = Mutex::new(());

/// A folder of its own, only this user's, gone when it is dropped.
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `bytes` as a JPEG of at most `most` bytes; None when this system cannot, or not in time.
pub(super) fn shrink(bytes: &[u8], ext: &str, most: usize) -> Option<Vec<u8>> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let until = Instant::now() + WITHIN;
    let name = format!("fibo-picture-{}", uuid::Uuid::new_v4().simple());
    let dir = Scratch(std::env::temp_dir().join(name));
    fibo_platform::fs::create_private_dir(&dir.0).ok()?;
    // The bytes that were checked, not the file again: it may have changed since.
    let from = dir.0.join(format!("from.{ext}"));
    fibo_platform::fs::write_private(&from, bytes).ok()?;
    for (i, longest) in TRIES.into_iter().enumerate() {
        let to = dir.0.join(format!("{i}.jpg"));
        run(
            fibo_platform::picture::jpeg_command(&from, &to, longest)?,
            until,
        )?;
        if let Some(small) = small(&to, most) {
            return Some(small);
        }
    }
    None
}

fn small(path: &Path, most: usize) -> Option<Vec<u8>> {
    let len = std::fs::metadata(path).ok()?.len();
    (len > 0 && len <= most as u64).then(|| std::fs::read(path).ok())?
}

fn run(mut command: Command, until: Instant) -> Option<()> {
    let mut child = command.spawn().ok()?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success().then_some(()),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}
