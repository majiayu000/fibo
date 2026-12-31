#[macro_use]
extern crate fibo_core;

use std::io::Write;

mod control;
mod hook_errors;
mod hooks_cmd;
mod plugins_cmd;
mod programs;
mod relay;
mod remote;
mod remote_log;
mod themes_cmd;

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let ran = if args.next().as_deref() == Some("claude-quota") {
        if args.peek().is_some_and(|s| s == "usage") {
            apply_language();
        }
        fibo_host::claude_quota::run(args)
    } else {
        run()
    };
    let code = match ran {
        Ok(()) => 0,
        Err(err) => {
            // A relay worker can outlive the host reading its stderr during handoff.
            if fibo_core::delivery::host_absent(&err) {
                let _ = writeln!(
                    std::io::stderr(),
                    "fibo: {}",
                    t!("Fibo 没在运行：先打开 Fibo 再试（{err}）", err)
                );
            } else {
                let _ = writeln!(std::io::stderr(), "fibo: {err}");
            }
            1
        }
    };
    std::process::exit(code);
}

/// Apps opened from Finder inherit launchd's soft limit of 256 descriptors. Each terminal
/// holds a PTY plus its stream sockets, so about fifty terminals exhausted it and the host
/// exited with EMFILE, leaving every pane black. Raise the soft limit as far as allowed.
fn raise_open_file_limit() {
    match fibo_platform::process::raise_open_file_limit() {
        Ok(Some(wanted)) => log::info!("open file limit raised to {wanted}"),
        Ok(None) => (),
        Err(e) => log::warn!("open file limit: {e}"),
    }
}

fn apply_language() {
    use fibo_core::i18n::{self, Choice};
    let env_choice = std::env::var("MOORING_LANG")
        .ok()
        .and_then(|v| Choice::from_key(&v));
    let saved_choice = fibo_core::agent::config_dir()
        .and_then(|dir| std::fs::read_to_string(dir.join("language")).ok())
        .and_then(|text| Choice::from_key(&text));
    let choice = env_choice.or(saved_choice).unwrap_or(Choice::Auto);
    i18n::set(choice.resolve(&fibo_platform::desktop::preferred_languages()));
}

fn run() -> std::io::Result<()> {
    // An install from before the rename to Mooring: its variables and config first.
    fibo_core::legacy::adopt_old_env();
    fibo_core::legacy::move_old_config();
    apply_language();
    // Declared CLIs first: every later lookup of an Agent reads the registry.
    fibo_core::agent::install();
    fibo_core::rule::install();
    fibo_core::hook::install();
    let mut args = std::env::args().skip(1);
    let name = args.next();
    let cmd = match name.as_deref() {
        Some("-h" | "--help" | "help") => {
            match args.next().as_deref() {
                Some("--all") => println!("{}", control::usage_all()),
                _ => println!("{}", control::usage()),
            }
            return Ok(());
        }
        None => return Err(usage_error(t!("缺少命令").into())),
        Some(name) => control::command(name).ok_or_else(|| unknown_command(name))?,
    };
    // Every command is checked against its declared flags before it acts, so a typo or a
    // `--help` never runs it with defaults.
    let rest = control::verb_to_flag(cmd, args.collect());
    if control::check(cmd, &rest)? {
        println!("{}", cmd.usage());
        return Ok(());
    }
    let mut args = rest.into_iter();
    // The host and the relay worker keep a file (each sets it up below); every other
    // command prints warnings where its caller reads them.
    if !matches!(cmd.name, "serve" | "remote") {
        let _ = fibo_platform::log_file::init(fibo_platform::log_file::Sink::Stderr(
            log::LevelFilter::Warn,
        ));
    }
    match cmd.name {
        "serve" => {
            let mut remaining = Vec::new();
            let mut days = 7;
            let mut takeover = false;
            let mut expected = None;
            while let Some(arg) = args.next() {
                if arg == "--takeover" {
                    takeover = true;
                } else if let Some(instance) = arg.strip_prefix("--takeover=") {
                    expected = Some(instance.to_owned());
                } else if arg == "--recent-days" {
                    days = args
                        .next()
                        .and_then(|d| d.parse::<u64>().ok())
                        .ok_or_else(|| {
                            std::io::Error::other(t!("--recent-days 要跟一个天数，比如 7"))
                        })?;
                } else {
                    remaining.push(arg);
                }
            }
            let runtime = runtime_dir(remaining.into_iter())?;
            let root = std::path::Path::new(&runtime);
            // Before anything else writes: from here stderr ends up in host.log too. A log that
            // cannot be opened does not keep the host from serving. The runtime is made
            // private here, as the window does, before the log's file lands in it.
            if !root.exists() {
                fibo_platform::fs::create_private_dir(root)?;
            }
            if let Err(e) = fibo_platform::log_file::init(fibo_platform::log_file::Sink::File {
                path: &root.join("host.log"),
                stderr: fibo_platform::log_file::Stderr::Join,
            }) {
                eprintln!("fibo: host.log: {e}");
            }
            raise_open_file_limit();
            fibo_core::plugin_context::set_runtime(root);
            plugins_cmd::write_agents_md();
            fibo_host::cli_setup::install(root);
            fibo_host::start_mirrors();
            let roots = fibo_host::recognition::roots()?;
            if takeover || expected.is_some() {
                fibo_host::serve_taking_over(root, roots, days, expected.as_deref())
            } else {
                fibo_host::serve_with_options(root, roots, days)
            }
        }
        "scan" => scan(args),
        // Where another machine's window forwards to: this host's socket, as every
        // command finds it (`--runtime`, MOORING_RUNTIME, else the app's own runtime).
        "socket" => {
            println!("{}", control::Args::parse(args, cmd)?.socket.display());
            Ok(())
        }
        name if control::DRIVES.contains(&name) => control::run(cmd, args),
        "remote" => remote::run(args),
        "hook" => hook(args),
        "hooks" => hooks_cmd::run(args),
        "setup" => fibo_host::cli_setup_cmd::run(args),
        "plugins" => plugins_cmd::run(args),
        "themes" => themes_cmd::run(args),
        "--skill" => {
            match args.next().as_deref() {
                None => print!("{}", control::skill()),
                Some("plugins") => print!("{}", control::plugins_skill()),
                Some("manager") => print!("{}", fibo_host::manager::rules()),
                Some("session") => {
                    print!("{}", control::session_skill());
                    print!("{}", control::session_reminder());
                }
                Some(other) => {
                    return Err(std::io::Error::other(t!(
                        "没有叫 {other} 的说明；有：fibo --skill、fibo --skill plugins、fibo --skill manager、fibo --skill session",
                        other
                    )));
                }
            }
            Ok(())
        }
        "--version" => {
            println!(
                "fibo {} (protocol {}.{} experimental)",
                env!("CARGO_PKG_VERSION"),
                fibo_host::PROTOCOL_MAJOR,
                fibo_host::PROTOCOL_MINOR
            );
            Ok(())
        }
        other => Err(usage_error(t!("{other} 还没有接上", other))),
    }
}
/// One line naming what was likely meant, instead of the whole usage again.
fn unknown_command(name: &str) -> std::io::Error {
    let what = match control::suggest(name) {
        Some(meant) => t!(
            "没有 {name} 这个命令。是不是想用 fibo {meant}？看全部命令：fibo --help",
            name,
            meant
        ),
        None => t!("没有 {name} 这个命令。看全部命令：fibo --help", name),
    };
    std::io::Error::new(std::io::ErrorKind::InvalidInput, what)
}
fn usage_error(what: String) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        t!("{what}\n用法：\n{usage}", what, usage = control::usage()),
    )
}

fn runtime_dir(mut args: impl Iterator<Item = String>) -> std::io::Result<String> {
    let mut runtime = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--runtime" => {
                runtime = Some(args.next().ok_or_else(missing_runtime)?);
            }
            other => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    t!("不认识的参数 {other}", other),
                ));
            }
        }
    }
    runtime.ok_or_else(missing_runtime)
}
fn missing_runtime() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        t!("缺少 --runtime <目录>：后台的运行目录"),
    )
}

fn scan(args: impl Iterator<Item = String>) -> std::io::Result<()> {
    use fibo_core::protocol::*;
    let runtime = runtime_dir(args)?;
    match rpc(
        &std::path::Path::new(&runtime).join("workbench.sock"),
        &Request::RefreshAgents,
    )? {
        Reply::Workspace(w) => println!(
            "{}",
            t!(
                "{sessions} 个 Agent 会话，{terminals} 个终端",
                sessions = w.agent_sessions.len(),
                terminals = w.terminals.len()
            )
        ),
        other => {
            return Err(std::io::Error::other(t!(
                "后台的回复不对：{other}",
                other = format!("{other:?}")
            )));
        }
    }
    Ok(())
}
fn hook(mut args: impl Iterator<Item = String>) -> std::io::Result<()> {
    use fibo_core::protocol::RUNTIME_ENV;
    let mut runtime = None;
    let mut agent = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--runtime" => runtime = args.next(),
            "--agent" => agent = args.next(),
            "install" | "uninstall" | "status" => {
                return Err(std::io::Error::other(t!(
                    "要管理 hook 请用 fibo hooks {arg}（多一个 s）；fibo hook 是 Agent 的 hook 自己调用的",
                    arg
                )));
            }
            _ => {
                return Err(std::io::Error::other(t!(
                    "fibo hook 不认识 {arg}；它是 Agent 的 hook 自己调用的，要管理 hook 请用 fibo hooks",
                    arg
                )));
            }
        }
    }
    // Installed hooks run for every session; outside a Fibo terminal there is no host.
    let Some(runtime) = runtime.or_else(|| std::env::var(RUNTIME_ENV).ok()) else {
        return Ok(());
    };
    let result = hook_send(&runtime, agent.as_deref());
    if let Err(e) = &result {
        hook_errors::record(std::path::Path::new(&runtime), agent.as_deref(), e);
    }
    result
}

/// What `fibo hook` does once it knows its host: read the payload and hand it over.
fn hook_send(runtime: &str, agent: Option<&str>) -> std::io::Result<()> {
    use fibo_core::{model::Agent, protocol::*};
    use std::io::Read;
    let agent = agent
        .and_then(Agent::from_executable)
        .ok_or_else(|| std::io::Error::other(t!("fibo hook 要写 --agent codex|claude|grok")))?;
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1024 * 1024 {
        return Err(std::io::Error::other(t!("hook 传来的内容超过 1 MiB")));
    }
    // A `claude -p` some tool runs inside the terminal (remem's summaries) inherits its
    // FIBO_TERMINAL and fires the same hooks: it is not the terminal's conversation.
    if fibo_host::hooks::from_headless_run(agent) {
        return Ok(());
    }
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(std::io::Error::other)?;
    let cli_id = value["session_id"]
        .as_str()
        .ok_or_else(|| std::io::Error::other(t!("hook 传来的内容没有 session_id")))?;
    // An absent path is resolved from the daemon's SQLite index, never by walking HOME.
    let transcript = value["transcript_path"].as_str().unwrap_or("").to_owned();
    let request = Request::Hook {
        runtime: agent,
        pid: fibo_platform::process::parent(),
        cli_session_id: cli_id.into(),
        transcript,
        ended: value["hook_event_name"] == "SessionEnd",
        event: value["hook_event_name"].as_str().map(str::to_owned),
        facts: fibo_host::content::hook_facts(&value),
        terminal: fibo_host::terminal_env(),
        token: fibo_host::hook_token_env(),
        cwd: value["cwd"].as_str().unwrap_or("").to_owned(),
    };
    let root = std::path::Path::new(runtime);
    let reply = match rpc(&root.join("hook.sock"), &request) {
        Ok(reply) => reply,
        // Fall back to workbench.sock when talking to an older host without hook.sock.
        Err(err) if fibo_core::delivery::host_absent(&err) => {
            rpc(&root.join("workbench.sock"), &request)?
        }
        Err(err) => return Err(err),
    };
    match reply {
        // A host from before 2026-11-24 still answers with the whole workspace.
        Reply::Ok | Reply::Workspace(_) => Ok(()),
        other => Err(std::io::Error::other(t!(
            "后台的回复不对：{other}",
            other = format!("{other:?}")
        ))),
    }
}
