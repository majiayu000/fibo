//! Another computer through the relay, asked of this host: pair one here (as `fibo remote
//! pair --computer`), or join one (as `fibo remote join`). 「也配反方向」 sends both, one to
//! each host (docs/decisions/2026-12-16-pair-back.md).
use super::super::remote::Supervisor;
use fibo_core::protocol::Reply;
use std::io;

pub(super) fn pair(remote: &Supervisor, name: &str) -> io::Result<Reply> {
    let relay = remote.relay();
    if relay.is_empty() || !remote.enabled() {
        return Err(io::Error::other(t!(
            "这台还没挂在中继上：先在设置 › 手机与远程里打开「让手机连过来」"
        )));
    }
    let alts: Vec<String> = remote.also().into_iter().map(|a| a.relay).collect();
    let (_, link) =
        crate::devices::pair_computer_link(&remote.socket(), &relay, &alts, name.trim())?;
    remote.refresh();
    Ok(Reply::Text(link))
}

pub(super) fn join(link: &str, name: Option<&str>) -> io::Result<Reply> {
    let (host, joined) = crate::computer_join::join(link, name)?;
    Ok(Reply::Text(crate::computer_join::told(&host, joined)))
}
