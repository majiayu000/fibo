//! `fibo backup`: the dated copies of the user's own data, and opening one of them when the
//! database itself no longer opens. The window's failure page runs the same command.
use super::Args;
use std::io;

pub(super) fn backup(a: Args) -> io::Result<()> {
    let root = a.socket.parent().unwrap_or(&a.socket);
    if !a.has_arg(0) {
        return list(root);
    }
    let verb = a.arg(0, "restore")?;
    if verb != "restore" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            t!("fibo backup 没有 {verb}；有 restore", verb),
        ));
    }
    let done = fibo_host::restore_backup(root, a.arg(1, t!("备份的名字"))?)?;
    println!("{}", t!("已换成这份备份，下次启动就用它"));
    if let Some(kept) = done.kept {
        println!("{}", t!("原来的库没有删，在 {path}", path = kept.display()));
    }
    if done.receipts_lost {
        println!(
            "{}",
            t!("原来的库读不出最近的操作记录：手机这时重发的操作可能会再做一遍，先看屏幕")
        );
    }
    Ok(())
}

fn list(root: &std::path::Path) -> io::Result<()> {
    use fibo_core::backup::{list, Kind, DIR};
    let all = list(root)?;
    if all.is_empty() {
        println!("{}", t!("还没有备份"));
        return Ok(());
    }
    println!("{}", root.join(DIR).display());
    for backup in all {
        let kind = match backup.kind {
            Kind::Daily => t!("每天"),
            Kind::Build => t!("换新版本之前"),
        };
        println!("{}  {}  {kind}", backup.name(), backup.when());
    }
    Ok(())
}
