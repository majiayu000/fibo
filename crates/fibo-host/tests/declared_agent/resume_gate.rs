//! A shell builtin waits without spawning a helper or pressing Enter in the terminal.
use super::shell_quote;
use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, path::PathBuf, process::Command};

pub(super) struct Gate {
    path: PathBuf,
    _reader: fs::File,
    writer: fs::File,
}

impl Gate {
    pub(super) fn new(path: PathBuf) -> Self {
        let made = Command::new("mkfifo").arg(&path).status().unwrap();
        assert!(made.success());
        // Neither open waits for the CLI. Keep a reader so a signal sent before the shell
        // opens its end stays queued. Use separate ends rather than assuming O_RDWR works.
        let reader = fs::File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
            .unwrap();
        let writer = fs::File::options()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
            .unwrap();
        Self {
            path,
            _reader: reader,
            writer,
        }
    }

    pub(super) fn wait(&self) -> String {
        format!(
            "read -r gate < {} || exit 1; ",
            shell_quote(&self.path.to_string_lossy())
        )
    }

    pub(super) fn advance(&mut self) {
        self.writer.write_all(b"\n").unwrap();
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        // On a Host::wait timeout, prevent a late open before closing the writer. A shell
        // already in read sees EOF and exits instead of advancing to the next stage.
        let _ = fs::remove_file(&self.path);
    }
}
