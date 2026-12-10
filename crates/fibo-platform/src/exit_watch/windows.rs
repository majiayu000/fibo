use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;
use windows_sys::Win32::Foundation::{ERROR_INVALID_PARAMETER, GetLastError, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CreateEventW, INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, SetEvent, WaitForMultipleObjects,
};

/// A blocked thread per watched process, since a wait on a handle has no shared queue to
/// join. They all report to one thread, so `on_exit` runs on one, as it does elsewhere.
/// Dropping signals a shared manual-reset stop event so waiter and dispatch threads exit.
pub struct ExitWatch {
    ended: Option<Sender<u32>>,
    stop: Arc<OwnedHandle>,
    dispatch: Option<JoinHandle<()>>,
}

impl ExitWatch {
    pub fn new(on_exit: impl Fn(u32) + Send + 'static) -> io::Result<Self> {
        // SAFETY: manual-reset, initially unsignaled unnamed event owned by `OwnedHandle`.
        let raw_stop = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if raw_stop.is_null() {
            return Err(io::Error::last_os_error());
        }
        let stop = Arc::new(unsafe { OwnedHandle::from_raw_handle(raw_stop) });
        let (ended, reports) = channel();
        let dispatch = std::thread::spawn(move || {
            for pid in reports {
                on_exit(pid);
            }
        });
        Ok(Self {
            ended: Some(ended),
            stop,
            dispatch: Some(dispatch),
        })
    }

    pub fn watch(&self, pid: u32) -> io::Result<bool> {
        let Some(ended) = self.ended.clone() else {
            return Ok(false);
        };
        // SAFETY: the handle goes straight into an OwnedHandle.
        let raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if raw.is_null() {
            if unsafe { GetLastError() } == ERROR_INVALID_PARAMETER {
                return Ok(false);
            }
            return Err(io::Error::last_os_error());
        }
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        let stop = Arc::clone(&self.stop);
        std::thread::spawn(move || {
            let handles = [process.as_raw_handle(), stop.as_raw_handle()];
            // SAFETY: both handles stay open for the duration of the wait.
            let waited = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
            if waited == WAIT_OBJECT_0 {
                let _ = ended.send(pid);
            }
        });
        Ok(true)
    }
}

impl Drop for ExitWatch {
    fn drop(&mut self) {
        // SAFETY: `self.stop` is a valid event handle until dropped after waking waiters.
        unsafe {
            SetEvent(self.stop.as_raw_handle());
        }
        self.ended.take();
        if let Some(dispatch) = self.dispatch.take()
            && dispatch.thread().id() != std::thread::current().id()
        {
            let _ = dispatch.join();
        }
    }
}
