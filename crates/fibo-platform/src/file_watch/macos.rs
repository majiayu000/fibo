//! FSEvents for what changes under the roots, including replay from a durable checkpoint,
//! and a vnode watch per followed file. No polling.
use super::{Batch, Callback, Event, deliver, flag};
use std::{
    ffi::{CStr, CString, c_char, c_void},
    io,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    ptr,
    sync::{Arc, Mutex},
};
type Ref = *const c_void;
#[repr(C)]
struct Context {
    version: isize,
    info: *mut c_void,
    retain: Option<unsafe extern "C" fn(Ref) -> Ref>,
    release: Option<unsafe extern "C" fn(Ref)>,
    description: Option<unsafe extern "C" fn(Ref) -> Ref>,
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(allocator: Ref, text: *const c_char, encoding: u32) -> Ref;
    fn CFArrayCreate(allocator: Ref, values: *const Ref, count: isize, callbacks: Ref) -> Ref;
    fn CFRelease(value: Ref);
}
#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn FSEventsGetCurrentEventId() -> u64;
    fn FSEventStreamCreate(
        allocator: Ref,
        callback: unsafe extern "C" fn(
            Ref,
            *mut c_void,
            usize,
            *mut c_void,
            *const u32,
            *const u64,
        ),
        context: *mut Context,
        paths: Ref,
        since: u64,
        latency: f64,
        flags: u32,
    ) -> Ref;
    fn FSEventStreamSetDispatchQueue(stream: Ref, queue: Ref);
    fn FSEventStreamStart(stream: Ref) -> u8;
    fn FSEventStreamStop(stream: Ref);
    fn FSEventStreamInvalidate(stream: Ref);
    fn FSEventStreamRelease(stream: Ref);
}
unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attr: Ref) -> Ref;
    fn dispatch_sync_f(
        queue: Ref,
        context: *mut c_void,
        callback: unsafe extern "C" fn(*mut c_void),
    );
    fn dispatch_release(queue: Ref);
}
pub struct Watch {
    stream: Ref,
    queue: Ref,
    /// The stream's context points in here, so it lives as long as the stream.
    _callback: Arc<Callback>,
    vnodes: Vnodes,
}
const MAX_CALLBACK_EVENTS: usize = 16_384;

unsafe extern "C" fn callback(
    _: Ref,
    info: *mut c_void,
    count: usize,
    paths: *mut c_void,
    flags: *const u32,
    ids: *const u64,
) {
    // FSEvents owns these arrays until this callback returns. Do not retain pointers.
    let context = unsafe { &*(info as *const Callback) };
    if count > MAX_CALLBACK_EVENTS {
        let mut overflow = context.overflow();
        for i in MAX_CALLBACK_EVENTS..count {
            let path = unsafe { CStr::from_ptr(*(paths as *const *const c_char).add(i)) };
            let path = PathBuf::from(std::ffi::OsString::from_vec(path.to_bytes().to_vec()));
            overflow.record(&path, unsafe { *flags.add(i) }, &context.roots);
        }
    }
    let events: Vec<_> = (0..count.min(MAX_CALLBACK_EVENTS))
        .map(|i| unsafe {
            let path = CStr::from_ptr(*(paths as *const *const c_char).add(i));
            Event {
                path: PathBuf::from(std::ffi::OsString::from_vec(path.to_bytes().to_vec())),
                flags: *flags.add(i),
                id: *ids.add(i),
            }
        })
        .filter(|e| context.wants(e))
        .collect();
    deliver(context, Batch { events });
}
unsafe extern "C" fn barrier(_: *mut c_void) {}
/// The paths FSEvents is asked to watch: each root itself, existing or not. FSEvents
/// matches by path, so a root a CLI has not created yet is reported when it appears.
/// Watching its nearest existing ancestor instead meant the home folder for `~/.pi` and
/// `~/.omp`: every change in it went through the stream, and FSEvents answered the load
/// with must-scan events for the home folder, which recovery widened to every root, so
/// the host rescanned all logs every few seconds and never left 「正在识别会话…」.
fn watched(roots: &[PathBuf]) -> std::collections::BTreeSet<PathBuf> {
    roots
        .iter()
        .map(|root| super::normalized(root).unwrap_or_else(|_| root.clone()))
        .collect()
}
pub fn current_id() -> u64 {
    unsafe { FSEventsGetCurrentEventId() }
}
impl Watch {
    pub fn start(callback_context: Arc<Callback>, since: u64) -> io::Result<Self> {
        let paths: Vec<CString> = watched(&callback_context.roots)
            .iter()
            .map(|p| CString::new(p.as_os_str().as_bytes()).map_err(io::Error::other))
            .collect::<io::Result<_>>()?;
        unsafe {
            let strings: Vec<_> = paths
                .iter()
                .map(|p| CFStringCreateWithCString(ptr::null(), p.as_ptr(), 0x08000100))
                .collect();
            if strings.iter().any(|s| s.is_null()) {
                for s in strings.into_iter().filter(|s| !s.is_null()) {
                    CFRelease(s);
                }
                return Err(io::Error::other("invalid FSEvents path"));
            }
            let array = CFArrayCreate(
                ptr::null(),
                strings.as_ptr(),
                strings.len() as isize,
                ptr::null(),
            );
            let mut context = Context {
                version: 0,
                info: Arc::as_ptr(&callback_context).cast_mut().cast(),
                retain: None,
                release: None,
                description: None,
            };
            // FileEvents | WatchRoot. Latency batches actual events; it is not a scan timer.
            let stream = FSEventStreamCreate(
                ptr::null(),
                callback,
                &mut context,
                array,
                since,
                0.2,
                0x10 | 0x4,
            );
            CFRelease(array);
            for s in strings {
                CFRelease(s);
            }
            if stream.is_null() {
                return Err(io::Error::other("FSEventStreamCreate failed"));
            }
            let queue = dispatch_queue_create(c"mooring.logs".as_ptr(), ptr::null());
            if queue.is_null() {
                FSEventStreamRelease(stream);
                return Err(io::Error::other("file-event dispatch queue unavailable"));
            }
            FSEventStreamSetDispatchQueue(stream, queue);
            let vnodes = match Vnodes::new(Arc::clone(&callback_context)) {
                Ok(v) => v,
                Err(error) => {
                    FSEventStreamInvalidate(stream);
                    FSEventStreamRelease(stream);
                    dispatch_release(queue);
                    return Err(error);
                }
            };
            let watch = Self {
                stream,
                queue,
                _callback: callback_context,
                vnodes,
            };
            if FSEventStreamStart(stream) == 0 {
                return Err(io::Error::other("FSEventStreamStart failed"));
            }
            Ok(watch)
        }
    }
    pub fn follow(&self, paths: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
        self.vnodes.follow(paths)
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            FSEventStreamStop(self.stream);
            FSEventStreamInvalidate(self.stream);
            // Wait for in-flight callbacks before freeing their context. Callback never blocks.
            dispatch_sync_f(self.queue, ptr::null_mut(), barrier);
            FSEventStreamRelease(self.stream);
            dispatch_release(self.queue);
        }
    }
}
// FSEvents may delay append notifications until a writer closes its descriptor.
// Only currently associated transcripts get a vnode watch; historical files do not.
struct Vnodes {
    fd: Arc<std::os::fd::OwnedFd>,
    files: Arc<Mutex<std::collections::HashMap<i32, (std::fs::File, PathBuf)>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
fn vnode_event(id: usize, filter: i16, flags: u16, fflags: u32) -> libc::kevent {
    libc::kevent {
        ident: id,
        filter,
        flags,
        fflags,
        data: 0,
        udata: ptr::null_mut(),
    }
}
impl Vnodes {
    fn new(context: Arc<Callback>) -> io::Result<Self> {
        use std::os::fd::{AsRawFd, FromRawFd};
        let raw = unsafe { libc::kqueue() };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = Arc::new(unsafe { std::os::fd::OwnedFd::from_raw_fd(raw) });
        if unsafe { libc::fcntl(raw, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let wake = vnode_event(0, libc::EVFILT_USER, libc::EV_ADD | libc::EV_CLEAR, 0);
        if unsafe { libc::kevent(raw, &wake, 1, ptr::null_mut(), 0, ptr::null()) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let files = Arc::new(Mutex::new(std::collections::HashMap::<
            i32,
            (std::fs::File, PathBuf),
        >::new()));
        let worker_files = files.clone();
        let worker_fd = fd.clone();
        let thread = std::thread::spawn(move || {
            loop {
                let mut events = [vnode_event(0, 0, 0, 0); 64];
                // Infinite kernel wait; changes or the explicit shutdown event are the only wakeups.
                let n = unsafe {
                    libc::kevent(
                        worker_fd.as_raw_fd(),
                        ptr::null(),
                        0,
                        events.as_mut_ptr(),
                        events.len() as i32,
                        ptr::null(),
                    )
                };
                if n < 0 {
                    let error = io::Error::last_os_error();
                    if error.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    eprintln!("vnode listener failed: {error}");
                    deliver(
                        &context,
                        Batch {
                            events: context
                                .roots
                                .iter()
                                .map(|p| Event {
                                    path: p.clone(),
                                    flags: flag::ROOT_CHANGED,
                                    id: 0,
                                })
                                .collect(),
                        },
                    );
                    break;
                }
                let mut batch = vec![];
                for event in &events[..n as usize] {
                    if event.filter == libc::EVFILT_USER {
                        return;
                    }
                    let mut files = worker_files.lock().unwrap_or_else(|p| p.into_inner());
                    let key = event.ident as i32;
                    if let Some((_, path)) = files.get(&key) {
                        batch.push(Event {
                            path: path.clone(),
                            flags: if event.fflags & libc::NOTE_REVOKE != 0 {
                                flag::MUST_SCAN
                            } else {
                                0
                            },
                            id: 0,
                        });
                    }
                    if event.fflags & (libc::NOTE_DELETE | libc::NOTE_RENAME | libc::NOTE_REVOKE)
                        != 0
                    {
                        files.remove(&key);
                    }
                }
                deliver(&context, Batch { events: batch });
            }
        });
        Ok(Self {
            fd,
            files,
            thread: Some(thread),
        })
    }
    fn follow(&self, paths: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
        let mut added = vec![];
        use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
        let mut files = self
            .files
            .lock()
            .map_err(|_| io::Error::other("vnode watch lock poisoned"))?;
        files.retain(|_, (_, path)| paths.contains(path));
        for path in paths {
            if files.values().any(|(_, p)| p == path) {
                continue;
            }
            let file = match std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_EVTONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW)
                .open(path)
            {
                Ok(file) => file,
                Err(e) if crate::fs::out_of_files(&e) => return Err(e),
                // Gone, or not to be opened: FSEvents still reports its folder, and the
                // other logs are followed.
                Err(_) => continue,
            };
            let change = vnode_event(
                file.as_raw_fd() as usize,
                libc::EVFILT_VNODE,
                libc::EV_ADD | libc::EV_CLEAR,
                libc::NOTE_WRITE
                    | libc::NOTE_EXTEND
                    | libc::NOTE_DELETE
                    | libc::NOTE_RENAME
                    | libc::NOTE_REVOKE,
            );
            if unsafe {
                libc::kevent(
                    self.fd.as_raw_fd(),
                    &change,
                    1,
                    ptr::null_mut(),
                    0,
                    ptr::null(),
                )
            } < 0
            {
                return Err(io::Error::last_os_error());
            }
            files.insert(file.as_raw_fd(), (file, path.clone()));
            added.push(path.clone());
        }
        Ok(added)
    }
}
impl Drop for Vnodes {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        let wake = vnode_event(0, libc::EVFILT_USER, 0, libc::NOTE_TRIGGER);
        unsafe {
            libc::kevent(
                self.fd.as_raw_fd(),
                &wake,
                1,
                ptr::null_mut(),
                0,
                ptr::null(),
            );
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_root_is_watched_as_itself_not_its_ancestor() {
        let base = super::super::normalized(&std::env::temp_dir())
            .unwrap()
            .join(format!("fibo-watched-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let root = base.join(".pi/agent/sessions");
        let watched = super::watched(std::slice::from_ref(&root));
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(watched.into_iter().collect::<Vec<_>>(), vec![root]);
    }

    #[test]
    fn a_journal_wrap_past_the_callback_cap_still_wakes_the_listener() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let context = Callback {
            tx,
            overflow: Mutex::default(),
            roots: vec![PathBuf::from("/logs")],
        };
        let count = MAX_CALLBACK_EVENTS + 1;
        let path = CString::new("/outside/journal").unwrap();
        let mut paths = vec![path.as_ptr(); count];
        let mut flags = vec![0; count];
        flags[MAX_CALLBACK_EVENTS] = flag::IDS_WRAPPED;
        let ids = vec![2; count];
        // SAFETY: each array has count entries, and the context and C string outlive the call.
        unsafe {
            callback(
                ptr::null(),
                ptr::from_ref(&context).cast_mut().cast(),
                count,
                paths.as_mut_ptr().cast(),
                flags.as_ptr(),
                ids.as_ptr(),
            );
        }
        assert!(
            rx.try_recv().is_ok(),
            "a capped journal wrap must wake the listener"
        );
        let overflow = std::mem::take(&mut *context.overflow());
        assert!(overflow.scopes.is_empty());
        assert!(
            overflow.ids_wrapped,
            "the callback tail discarded the journal wrap"
        );
        assert!(context.overflow().is_empty());
    }
}
