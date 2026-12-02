//! Verify a full commit using a clean, temporary checkout, leaving the implementation checkout alone.
use super::*;
use std::process::Command;

pub(super) fn verify(a: Args) -> io::Result<()> {
    let hash = a.arg(0, t!("提交"))?;
    let (program, args) = a
        .rest
        .split_first()
        .ok_or_else(|| io::Error::other(a.usage()))?;
    verify_in(&std::env::current_dir()?, hash, program, args)
}

fn verify_in(cwd: &Path, hash: &str, program: &str, args: &[String]) -> io::Result<()> {
    if !matches!(hash.len(), 40 | 64) || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(io::Error::other(t!("请指定完整的 Git 提交 ID")));
    }
    let checkout_env = [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
    ];
    let git = |cwd: &Path| {
        let mut command = fibo_core::git::command(cwd);
        for key in checkout_env {
            command.env_remove(key);
        }
        command.args(["-c", "core.hooksPath="]);
        command
    };
    let found = git(cwd)
        .args(["rev-parse", "--verify", &format!("{hash}^{{commit}}")])
        .output()?;
    if !found.status.success()
        || !String::from_utf8_lossy(&found.stdout)
            .trim()
            .eq_ignore_ascii_case(hash)
    {
        return Err(io::Error::other(t!("没有找到指定提交 {hash}", hash)));
    }
    let checkout = std::env::temp_dir().join(format!("fibo-verify-{}", uuid::Uuid::new_v4()));
    if !git(cwd)
        .args(["worktree", "add", "--detach", "--"])
        .arg(&checkout)
        .arg(hash)
        .status()?
        .success()
    {
        return Err(io::Error::other(t!("无法为 {hash} 创建独立工作树", hash)));
    }
    let mut check = Command::new(program);
    fibo_platform::process::no_console(&mut check);
    for key in checkout_env {
        check.env_remove(key);
    }
    let result = check.args(args).current_dir(&checkout).status();
    let unchanged = git(&checkout)
        .args(["rev-parse", "--verify", "HEAD"])
        .output()
        .is_ok_and(|out| {
            out.status.success()
                && String::from_utf8_lossy(&out.stdout)
                    .trim()
                    .eq_ignore_ascii_case(hash)
        });
    let removed = git(cwd)
        .args(["worktree", "remove", "--force", "--"])
        .arg(&checkout)
        .status()?;
    if !removed.success() {
        return Err(io::Error::other(t!(
            "独立工作树仍在 {path}",
            path = checkout.display()
        )));
    }
    if !unchanged {
        return Err(io::Error::other(t!(
            "复核期间改变了提交，结果无法绑定到 {hash}",
            hash
        )));
    }
    let status = result?;
    let code = status.code().unwrap_or(-1);
    println!("fibo-verified-commit {} {code}", hash.to_ascii_lowercase());
    if !status.success() {
        return Err(io::Error::other(t!("复核失败（退出码 {code}）", code)));
    }
    Ok(())
}
