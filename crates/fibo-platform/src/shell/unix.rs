use std::ffi::OsString;
use std::path::PathBuf;

/// The system's own default: macOS's, which `/etc/zprofile` extends; on Linux what
/// `/etc/environment` gives a login on Ubuntu, since bash's `/etc/profile` there adds nothing.
pub const SYSTEM_PATH: &str = if cfg!(target_os = "linux") {
    "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/snap/bin"
} else {
    "/usr/bin:/bin:/usr/sbin:/sbin"
};

pub const PATH_SEPARATOR: &str = ":";

pub fn sh() -> OsString {
    "/bin/sh".into()
}

/// `$SHELL`, else the account's: an app started with a clean environment has no `$SHELL`.
pub fn login_shell() -> Option<PathBuf> {
    if let Some(shell) = std::env::var_os("SHELL").filter(|s| !s.is_empty()) {
        return Some(shell.into());
    }
    // SAFETY: getpwuid returns a pointer to static storage or null, read at once here.
    unsafe {
        let entry = libc::getpwuid(libc::getuid());
        if entry.is_null() || (*entry).pw_shell.is_null() {
            return None;
        }
        let shell = std::ffi::CStr::from_ptr((*entry).pw_shell);
        Some(std::ffi::OsStr::from_encoded_bytes_unchecked(shell.to_bytes()).into())
    }
}

/// `$SHELL`, else the first of the usual ones here: zsh is macOS's own, and most Linux has none.
pub fn interactive() -> String {
    std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            ["/bin/zsh", "/bin/bash"]
                .into_iter()
                .find(|s| std::path::Path::new(s).exists())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "/bin/sh".into())
}

pub fn stay(shell: &str) -> Vec<String> {
    vec![shell.into(), "-l".into()]
}

pub use super::quote_posix as quote;

pub fn past_functions(program: &str) -> String {
    format!("command {program}")
}

/// The command and its argument never share a string: the argument stays `$1`.
pub fn run_then_stay(shell: &str, command: &str, argument: Option<&str>) -> Vec<String> {
    let then = match after_exit(shell) {
        Some(report) => format!("{report}; exec {} -l", quote(shell)),
        None => format!("exec {} -l", quote(shell)),
    };
    let script = match argument {
        Some(_) => format!("{command} \"$1\"; {then}"),
        None => format!("{command}; {then}"),
    };
    let mut argv = vec![shell.into(), "-l".into(), "-i".into(), "-c".into(), script];
    if let Some(argument) = argument {
        argv.extend([shell.to_owned(), argument.to_owned()]);
    }
    argv
}

/// The shell stays the program's parent, as in `run_then_stay`: replaced by it, the terminal's
/// own process would be the program, which reads as a shell at its prompt.
pub fn run(shell: &str, command: &str, argument: Option<&str>) -> Vec<String> {
    let command = match argument {
        Some(_) => format!("{command} \"$1\""),
        None => command.to_owned(),
    };
    let script = match status(shell) {
        Some(status) => format!("{command}; exit {status}"),
        None => command,
    };
    let mut argv = vec![shell.into(), "-l".into(), "-i".into(), "-c".into(), script];
    if let Some(argument) = argument {
        argv.extend([shell.to_owned(), argument.to_owned()]);
    }
    argv
}

/// How this shell spells the last command's exit status; None for one not known here.
fn status(shell: &str) -> Option<&'static str> {
    match shell.rsplit('/').next().unwrap_or(shell) {
        "zsh" | "bash" | "sh" | "dash" | "ksh" | "mksh" => Some("$?"),
        "fish" => Some("$status"),
        _ => None,
    }
}

/// Run once the command has exited, before the shell takes over: its exit status as an
/// OSC 133 end mark the host keeps (`fibo=launch`: no start mark pairs with it), then the
/// modes a full-screen program turns on and leaves behind when it dies, so the shell after it
/// does not take mouse moves and keys as typed text (2026-11-19: a dead Codex left a prompt
/// full of `35;54;20M`). Mouse reporting, focus reports, the kitty keyboard stack, the cursor.
/// None for a shell whose language is not known here: the line then stays as it was.
fn after_exit(shell: &str) -> Option<String> {
    let status = status(shell)?;
    Some(format!("printf '{LAUNCH_EXIT}{RESET_MODES}' {status}"))
}

/// The end mark `run_then_stay` writes; `%d` is the exit status.
const LAUNCH_EXIT: &str = r"\033]133;D;%d;fibo=launch\007";
const RESET_MODES: &str =
    r"\033[?1000l\033[?1002l\033[?1003l\033[?1006l\033[?1015l\033[?1004l\033[<99u\033[?25h";

/// The login identity and locale pass; the login shell's profile adds the rest, `PATH` included.
/// So does the graphical session a login sits in: no profile sets it, and without it nothing in
/// the terminal can open a window, reach the clipboard, the keyring or `systemctl --user`.
pub fn login_env(vars: Vec<(OsString, OsString)>) -> Vec<(OsString, OsString)> {
    const PASS: [&str; 19] = [
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "TMPDIR",
        "LANG",
        "SSH_AUTH_SOCK",
        "__CF_USER_TEXT_ENCODING",
        "DISPLAY",
        "XAUTHORITY",
        "WAYLAND_DISPLAY",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
        "XDG_SESSION_TYPE",
        "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_DESKTOP",
        "DESKTOP_SESSION",
        "XDG_DATA_DIRS",
        "XDG_CONFIG_DIRS",
    ];
    let mut env: Vec<_> = vars
        .into_iter()
        .filter(|(k, _)| {
            k.to_str()
                .is_some_and(|k| PASS.contains(&k) || k.starts_with("LC_"))
        })
        .collect();
    // Started where no locale is set (from an ssh session, or a shell that has none), the
    // shells read every byte past ASCII as a character of its own: bash 3 dropped the `é` of
    // a typed path, zsh showed it as `<0303>`. A terminal app sets one in that case too;
    // only the character set is set here, so messages and formats stay as they were.
    let has_locale = env
        .iter()
        .any(|(k, _)| ["LANG", "LC_ALL", "LC_CTYPE"].iter().any(|n| k == n));
    if !has_locale {
        env.push(("LC_CTYPE".into(), UTF8_CTYPE.into()));
    }
    env.push(("PATH".into(), SYSTEM_PATH.into()));
    env
}

/// A locale every system of the kind has: macOS ships `UTF-8`, glibc builds `C.UTF-8` in.
const UTF8_CTYPE: &str = if cfg!(target_os = "macos") {
    "UTF-8"
} else {
    "C.UTF-8"
};

#[cfg(test)]
mod tests {
    use super::*;

    /// What runs in people's shells, and what older conversations were resumed with.
    #[test]
    fn commands_are_written_as_they_always_were() {
        assert_eq!(past_functions("codex"), "command codex");
        assert_eq!(quote("a'b"), r"'a'\''b'");
        assert_eq!(stay("/bin/zsh"), ["/bin/zsh", "-l"]);
        let report = after_exit("/bin/zsh").unwrap();
        assert_eq!(
            run_then_stay("/bin/zsh", "codex", None),
            [
                "/bin/zsh",
                "-l",
                "-i",
                "-c",
                &format!("codex; {report}; exec '/bin/zsh' -l")
            ]
        );
        assert_eq!(
            run_then_stay("/bin/zsh", "codex", Some("hi")),
            [
                "/bin/zsh",
                "-l",
                "-i",
                "-c",
                &format!("codex \"$1\"; {report}; exec '/bin/zsh' -l"),
                "/bin/zsh",
                "hi"
            ]
        );
        // A shell whose language is unknown gets the line it always got.
        assert_eq!(
            run_then_stay("/usr/bin/nu", "codex", None),
            [
                "/usr/bin/nu",
                "-l",
                "-i",
                "-c",
                "codex; exec '/usr/bin/nu' -l"
            ]
        );
    }

    /// The status reaches the mark in each shell that gets one, and the modes are reset after it.
    #[test]
    fn the_exit_status_and_the_reset_come_out_of_each_shell() {
        for shell in ["/bin/sh", "/bin/bash", "/bin/zsh", "/opt/homebrew/bin/fish"] {
            if !std::path::Path::new(shell).exists() {
                continue;
            }
            let argv = run_then_stay(shell, "(exit 7)", None);
            // Stop before the shell that stays: everything up to `exec` is what runs.
            let script = argv[4].split("; exec ").next().unwrap();
            let script = if shell.ends_with("fish") {
                script.replace("(exit 7)", "sh -c 'exit 7'")
            } else {
                script.to_owned()
            };
            let out = std::process::Command::new(shell)
                .args(["-c", &script])
                .output()
                .unwrap();
            let out = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.starts_with("\x1b]133;D;7;fibo=launch\x07\x1b[?1000l"),
                "{shell}: {out:?}"
            );
            assert!(out.ends_with("\x1b[<99u\x1b[?25h"), "{shell}: {out:?}");
        }
    }

    /// The command's own status is the terminal's, and no shell is left at a prompt after it.
    #[test]
    fn a_command_run_alone_ends_with_its_own_status() {
        for shell in ["/bin/sh", "/bin/bash", "/bin/zsh", "/opt/homebrew/bin/fish"] {
            if !std::path::Path::new(shell).exists() {
                continue;
            }
            let argv = run(shell, "sh -c 'exit 7'", None);
            assert_eq!(&argv[..4], [shell, "-l", "-i", "-c"]);
            let status = std::process::Command::new(shell)
                .args(["-c", &argv[4]])
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(7), "{shell}");
        }
        assert_eq!(run("/usr/bin/nu", "codex", None)[4], "codex");
    }

    /// A terminal opened inside a desktop session can still reach it: open a browser, paste an
    /// image, ask the keyring. Linux has no profile that would set these back.
    #[test]
    fn the_graphical_session_reaches_the_terminal() {
        let vars = [
            ("DISPLAY", ":0"),
            ("WAYLAND_DISPLAY", "wayland-0"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus"),
            ("XDG_CURRENT_DESKTOP", "ubuntu:GNOME"),
            ("CLAUDECODE", "1"),
        ]
        .map(|(k, v)| (k.into(), v.into()));
        let env = login_env(vars.to_vec());
        for (k, v) in &vars[..5] {
            assert!(
                env.contains(&(k.clone(), v.clone())),
                "{k:?} left out: {env:?}"
            );
        }
        assert!(!env.iter().any(|(k, _)| k == "CLAUDECODE"));
    }

    /// A host started with no locale (over ssh, or from a shell without one) still gives its
    /// terminals UTF-8 characters; one the launcher set is passed as it was, never replaced.
    #[test]
    fn terminals_get_utf8_characters_when_no_locale_is_set() {
        let ctype = |env: &[(OsString, OsString)]| {
            (env.iter().find(|(k, _)| k == "LC_CTYPE")).map(|(_, v)| v.clone())
        };
        let bare = login_env(vec![("HOME".into(), "/Users/u".into())]);
        assert_eq!(ctype(&bare), Some(UTF8_CTYPE.into()), "{bare:?}");
        assert!(!bare.iter().any(|(k, _)| k == "LANG" || k == "LC_ALL"));
        for set in [
            ("LANG", "zh_CN.UTF-8"),
            ("LC_ALL", "C"),
            ("LC_CTYPE", "ja_JP.eucJP"),
        ] {
            let env = login_env(vec![(set.0.into(), set.1.into())]);
            assert!(env.contains(&(set.0.into(), set.1.into())), "{env:?}");
            let added = env.iter().filter(|(k, _)| k == "LC_CTYPE").count();
            assert_eq!(added, usize::from(set.0 == "LC_CTYPE"), "{set:?}: {env:?}");
        }
    }

    #[test]
    fn linux_starts_from_the_path_a_login_gets() {
        let dirs: Vec<_> = std::env::split_paths(SYSTEM_PATH).collect();
        assert!(dirs.contains(&"/usr/bin".into()));
        if cfg!(target_os = "linux") {
            assert!(dirs.contains(&"/usr/local/bin".into()), "{dirs:?}");
            assert!(dirs.contains(&"/snap/bin".into()), "{dirs:?}");
        }
    }
}
