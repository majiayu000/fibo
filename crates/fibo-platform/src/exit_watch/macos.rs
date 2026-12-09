use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    sync::Arc,
    thread::JoinHandle,
};

const STOP_IDENT: usize = 0;

/// One blocking kqueue for every watched process; dropping wakes and joins its watcher thread.
pub struct ExitWatch {
    queue: Arc<OwnedFd>,
    handle: Option<JoinHandle<()>>,
}
impl ExitWatch {
    pub fn new(on_exit: impl Fn(u32) + Send + 'static) -> io::Result<Self> {
        let fd = unsafe { libc::kqueue() };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let queue = Arc::new(unsafe { OwnedFd::from_raw_fd(fd) });
        let stop_reg = libc::kevent {
            ident: STOP_IDENT,
            filter: libc::EVFILT_USER,
            flags: libc::EV_ADD | libc::EV_CLEAR,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        if unsafe {
            libc::kevent(
                queue.as_raw_fd(),
                &stop_reg,
                1,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        let thread_queue = queue.clone();
        let handle = std::thread::spawn(move || {
            loop {
                let mut event: libc::kevent = unsafe { std::mem::zeroed() };
                let result = unsafe {
                    libc::kevent(
                        thread_queue.as_raw_fd(),
                        std::ptr::null(),
                        0,
                        &mut event,
                        1,
                        std::ptr::null(),
                    )
                };
                if result < 0 {
                    let e = io::Error::last_os_error();
                    if e.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    eprintln!("Process exit subscription failed: {e}");
                    return;
                }
                if event.filter == libc::EVFILT_USER && event.ident == STOP_IDENT {
                    return;
                }
                if event.flags & libc::EV_ERROR != 0 {
                    let data = event.data;
                    eprintln!("Process exit event error: {data}");
                    continue;
                }
                on_exit(event.ident as u32);
            }
        });
        Ok(Self {
            queue,
            handle: Some(handle),
        })
    }
    pub fn watch(&self, pid: u32) -> io::Result<bool> {
        let event = libc::kevent {
            ident: pid as _,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD | libc::EV_ONESHOT,
            fflags: libc::NOTE_EXIT,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        if unsafe {
            libc::kevent(
                self.queue.as_raw_fd(),
                &event,
                1,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            )
        } < 0
        {
            let e = io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::ESRCH) {
                return Ok(false);
            }
            return Err(e);
        }
        Ok(true)
    }
}
impl Drop for ExitWatch {
    fn drop(&mut self) {
        let wake = libc::kevent {
            ident: STOP_IDENT,
            filter: libc::EVFILT_USER,
            flags: 0,
            fflags: libc::NOTE_TRIGGER,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        unsafe {
            libc::kevent(
                self.queue.as_raw_fd(),
                &wake,
                1,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            );
        }
        if let Some(handle) = self.handle.take()
            && handle.thread().id() != std::thread::current().id()
        {
            let _ = handle.join();
        }
    }
}
