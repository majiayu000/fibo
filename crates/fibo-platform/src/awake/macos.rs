//! An IOKit power assertion of the kind `caffeinate -i` takes, held by this process.
use std::ffi::{CStr, CString, c_char, c_void};
use std::io;
use std::ptr;
use std::time::Duration;

type Ref = *const c_void;
const UTF8: u32 = 0x0800_0100;
const DOUBLE: isize = 13; // kCFNumberDoubleType

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(allocator: Ref, text: *const c_char, encoding: u32) -> Ref;
    fn CFStringGetCString(text: Ref, buffer: *mut c_char, size: isize, encoding: u32) -> bool;
    fn CFNumberCreate(allocator: Ref, kind: isize, value: *const c_void) -> Ref;
    fn CFRelease(value: Ref);
}
#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionCreateWithDescription(
        kind: Ref,
        name: Ref,
        details: Ref,
        readable_reason: Ref,
        bundle_path: Ref,
        timeout: f64,
        timeout_action: Ref,
        id: *mut u32,
    ) -> i32;
    fn IOPMAssertionSetProperty(id: u32, property: Ref, value: Ref) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
    fn IOPSCopyPowerSourcesInfo() -> Ref;
    fn IOPSGetProvidingPowerSourceType(snapshot: Ref) -> Ref;
}

pub const SUPPORTED: bool = true;

/// A CoreFoundation object this file created.
struct Owned(Ref);
impl Owned {
    fn new(value: Ref) -> io::Result<Self> {
        if value.is_null() {
            return Err(io::Error::other("CoreFoundation object not created"));
        }
        Ok(Self(value))
    }
    fn text(text: &str) -> io::Result<Self> {
        let text = CString::new(text)?;
        // SAFETY: a NUL-terminated string that outlives the call, which copies it.
        Self::new(unsafe { CFStringCreateWithCString(ptr::null(), text.as_ptr(), UTF8) })
    }
    fn number(value: f64) -> io::Result<Self> {
        // SAFETY: the kind says `value` is a double; the call copies it.
        Self::new(unsafe { CFNumberCreate(ptr::null(), DOUBLE, (&raw const value).cast()) })
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: created by this file and released once.
        unsafe { CFRelease(self.0) }
    }
}

fn check(call: &str, code: i32) -> io::Result<()> {
    if code == 0 {
        return Ok(());
    }
    Err(io::Error::other(format!("{call}: {code:#x}")))
}

#[derive(Debug)]
pub struct Held(u32);

impl Held {
    pub fn new(why: &str, lease: Duration) -> io::Result<Self> {
        let kind = Owned::text("PreventUserIdleSystemSleep")?;
        let name = Owned::text(why)?;
        let release = Owned::text("TimeoutActionRelease")?;
        let mut id = 0;
        // SAFETY: the strings outlive the call; the details it leaves out may be null.
        check("IOPMAssertionCreateWithDescription", unsafe {
            IOPMAssertionCreateWithDescription(
                kind.0,
                name.0,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                lease.as_secs_f64(),
                release.0,
                &mut id,
            )
        })?;
        Ok(Self(id))
    }
    pub fn renew(&self, lease: Duration) -> io::Result<()> {
        let key = Owned::text("TimeoutSeconds")?;
        let lease = Owned::number(lease.as_secs_f64())?;
        // SAFETY: both objects outlive the call; an id no longer known is an error code.
        check("IOPMAssertionSetProperty", unsafe {
            IOPMAssertionSetProperty(self.0, key.0, lease.0)
        })
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: an id this process was given. One whose lease ran out is an error code.
        unsafe { IOPMAssertionRelease(self.0) };
    }
}

pub fn on_external_power() -> bool {
    // SAFETY: the snapshot is ours to release; the type is a string that lives as long as it,
    // copied out before that.
    unsafe {
        let Ok(snapshot) = Owned::new(IOPSCopyPowerSourcesInfo()) else {
            return false;
        };
        let kind = IOPSGetProvidingPowerSourceType(snapshot.0);
        let mut text = [0 as c_char; 32];
        !kind.is_null()
            && CFStringGetCString(kind, text.as_mut_ptr(), text.len() as isize, UTF8)
            && CStr::from_ptr(text.as_ptr()) == c"AC Power"
    }
}

#[cfg(test)]
mod tests {
    use super::super::Awake;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    /// The assertions the system lists for `pid`.
    fn listed(pid: u32) -> Vec<String> {
        let out = Command::new("/usr/bin/pmset")
            .args(["-g", "assertions"])
            .output()
            .unwrap();
        (String::from_utf8_lossy(&out.stdout).lines())
            .filter(|line| line.trim_start().starts_with(&format!("pid {pid}(")))
            .map(str::to_owned)
            .collect()
    }
    fn until(what: &str, ok: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Not a test: the process the one below kills.
    #[test]
    #[ignore = "started by a_killed_process_and_a_lease_run_out_let_go"]
    fn holds_until_killed() {
        let _awake = Awake::hold("fibo test, killed", Duration::from_secs(120)).unwrap();
        std::thread::sleep(Duration::from_secs(60));
    }

    #[test]
    fn a_killed_process_and_a_lease_run_out_let_go() {
        let me = std::process::id();
        let mine = |why: &str| {
            let found: Vec<_> = (listed(me).into_iter())
                .filter(|line| line.contains(why))
                .collect();
            assert!(
                (found.iter()).all(|line| line.contains(" PreventUserIdleSystemSleep ")),
                "{found:?}"
            );
            found.len()
        };
        let awake = Awake::hold("fibo test, dropped", Duration::from_secs(60)).unwrap();
        awake.renew(Duration::from_secs(90)).unwrap();
        assert_eq!(mine("fibo test, dropped"), 1, "renewing took a second one");
        drop(awake);
        assert_eq!(mine("fibo test, dropped"), 0);

        let short = Awake::hold("fibo test, lease", Duration::from_secs(1)).unwrap();
        until("the lease never ran out", || mine("fibo test, lease") == 0);
        assert!(short.renew(Duration::from_secs(60)).is_err());

        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["awake::imp::tests::holds_until_killed"])
            .args(["--exact", "--ignored"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        until("the child never held one", || listed(pid).len() == 1);
        child.kill().unwrap();
        child.wait().unwrap();
        until("a killed process still holds one", || {
            listed(pid).is_empty()
        });
    }
}
