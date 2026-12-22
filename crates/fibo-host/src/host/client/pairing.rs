//! What this host is asked about pairing over the relay: a phone or another computer paired
//! here (`fibo remote pair`, `--computer`), or a computer's link joined (`fibo remote join`).
//! 「也配反方向」 sends the last two, one to each host (docs/decisions/2026-12-16-pair-back.md).
use super::super::remote::Supervisor;
use fibo_core::protocol::Reply;
use std::io;

pub(super) fn phone(remote: &Supervisor, name: &str, role: &str) -> io::Result<Reply> {
    let relay = remote.relay();
    if relay.is_empty() {
        return Err(io::Error::other(t!("先填中继地址")));
    }
    let role = crate::devices::parse_role(role)?;
    let name = Some(name.trim())
        .filter(|n| !n.is_empty())
        .unwrap_or(t!("手机"));
    let alts: Vec<String> = remote.also().into_iter().map(|a| a.relay).collect();
    let (_, link) = crate::devices::pair_link(&remote.socket(), &relay, &alts, name, role)?;
    remote.refresh();
    Ok(Reply::Text(link))
}

pub(super) fn computer(remote: &Supervisor, name: &str) -> io::Result<Reply> {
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
