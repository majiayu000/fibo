//! Another computer on the relay (docs/decisions/2026-11-27-computers-over-relay.md): what
//! this machine tells one first, and on the computer that reaches it, its pairing kept and
//! its window's machine written down.
//!
//! - `fibo remote pair --relay <url> --computer --name <它的名字>` here pairs one, with full
//!   control, as `ssh` here would give.
//! - `fibo remote join '<link>' [--name <这台的名字>]` there keeps the link and adds this
//!   machine to its `machines.json` (`fibo_host::computer_join`).
//! - Its window then runs `fibo remote dial` (`dial.rs`) for this machine's socket.
use fibo_host::devices;
use fibo_remote::link::Link;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;

/// What a computer is told when its session opens: what `ssh` asks a machine before its
/// window forwards to it (attach.rs `remote_socket`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct About {
    pub home: String,
    pub shell: String,
    pub machine: String,
    pub name: String,
}

/// This machine's [`About`], one JSON line.
pub(super) fn about(socket: &Path) -> Vec<u8> {
    let machine = devices::machine(socket).ok();
    let about = About {
        home: fibo_platform::dirs::home_str().unwrap_or_default(),
        shell: fibo_platform::shell::interactive(),
        machine: machine.as_ref().map(|m| m.id.clone()).unwrap_or_default(),
        name: machine.map(|m| m.name).unwrap_or_default(),
    };
    let mut line = serde_json::to_vec(&about).unwrap_or_default();
    line.push(b'\n');
    line
}

pub(super) use fibo_host::computer_join::link_file;

pub(super) fn load_link(host: &str) -> io::Result<Link> {
    let file = link_file(host)?;
    let text = std::fs::read_to_string(&file).map_err(|e| {
        io::Error::other(t!(
            "没有 {host} 的中继配对（{e}）：先在那台电脑上运行 fibo remote pair --computer，再在这里 fibo remote join",
            host,
            e
        ))
    })?;
    Link::parse(&text).map_err(io::Error::other)
}
