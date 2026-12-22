//! Local paths for a standalone or sidebar forward.
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Where the standalone window keeps its forward and its per-host instance lock.
pub fn root(host: &str) -> io::Result<PathBuf> {
    Ok(standalone_root(&runtime()?, host))
}

/// The sidebar's socket belongs to one configuration of one machine. A retired
/// forward's name must never reach its replacement while requests can still resend.
pub struct EmbeddedPath(u64);

impl Default for EmbeddedPath {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

impl EmbeddedPath {
    pub fn root(&self) -> io::Result<PathBuf> {
        self.at(&runtime()?, std::process::id())
    }

    pub(super) fn at(&self, runtime: &Path, pid: u32) -> io::Result<PathBuf> {
        // Eleven characters fit the old shortest host path on macOS. The 50 bits
        // encode the pid and an 18-bit sequence without collisions or wraparound.
        if self.0 >= 1 << 18 {
            return Err(io::Error::other("embedded forward names exhausted"));
        }
        let mut number = (u64::from(pid) << 18) | self.0;
        let mut name = String::from("_");
        for _ in 0..10 {
            name.push(char::from(
                b"0123456789abcdefghijklmnopqrstuv"[(number & 31) as usize],
            ));
            number >>= 5;
        }
        Ok(runtime.join(name))
    }
}

/// Embedded directories hold only these sockets. A standalone directory also holds
/// its instance lock, and keeps its existing stable name.
pub(super) fn clear_embedded(local: &Path, both: bool) {
    if let Some(root) = local.parent()
        && root
            .file_name()
            .is_some_and(|n| n.as_encoded_bytes().starts_with(b"_"))
    {
        let _ = super::routes::clear_socket_names(local, both);
        let _ = std::fs::remove_dir(root);
    }
}

impl super::Host {
    /// A local window can have a custom --runtime. An attached socket's parent holds
    /// the forward, never this machine's logs or service.
    pub fn local_runtime(&self, socket: &Path) -> Option<PathBuf> {
        if self.attached() {
            runtime().ok()
        } else {
            socket.parent().map(Path::to_owned)
        }
    }
}

fn runtime() -> io::Result<PathBuf> {
    let home = fibo_platform::dirs::home().ok_or_else(|| io::Error::other("HOME unavailable"))?;
    Ok(fibo_core::legacy::runtime_dir(&home))
}

pub(super) fn standalone_root(runtime: &Path, host: &str) -> PathBuf {
    runtime.join("m").join(dir_name(host))
}
/// `user@host` or an ssh alias as one short folder name: a readable start and a hash of
/// the whole destination, so `alice@server` and `alice-server` never share a socket or a
/// lock, and the socket path stays under the 104-byte limit however long the host is.
pub(super) fn dir_name(host: &str) -> String {
    let start: String = (host.chars())
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    format!("{start}-{:08x}", host_hash(host) as u32)
}

fn host_hash(host: &str) -> u64 {
    // FNV-1a: the same name on every run and every build.
    host.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}
