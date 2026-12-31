use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "fibo-cli-en-{}-{}-{}",
            tag,
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn has_cjk(text: &str) -> bool {
    text.chars().any(|c| {
        ('\u{3400}'..='\u{4dbf}').contains(&c)
            || ('\u{4e00}'..='\u{9fff}').contains(&c)
            || ('\u{3000}'..='\u{303f}').contains(&c)
            || ('\u{ff00}'..='\u{ffef}').contains(&c)
    })
}

fn run_cli(home: &Path, envs: &[(&str, &str)], args: &[&str]) -> (bool, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_fibo"));
    cmd.args(args)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME");
    // Besides the language: run inside a Fibo terminal, the rest leads `--skill session` to
    // the person's real todos.
    for (name, _) in std::env::vars_os() {
        if (name.to_string_lossy()).starts_with("FIBO_")
            || name.to_string_lossy().starts_with("MOORING_")
        {
            cmd.env_remove(&name);
        }
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("spawn fibo");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn a_relay_error_keeps_its_exit_code_when_the_host_closes_stderr() {
    for log_available in [true, false] {
        let root = TempDir::new("relay");
        let log = root.path().join("host.log");
        if !log_available {
            std::fs::create_dir(&log).unwrap();
        }
        // An invalid address makes the worker fail before it dials anything.
        let mut worker = Command::new(env!("CARGO_BIN_EXE_fibo"));
        worker
            .env_clear()
            .env("HOME", root.path())
            .env("USERPROFILE", root.path())
            .env("MOORING_LANG", "en")
            .args(["remote", "--relay", "bad address", "--report", "--runtime"])
            .arg(root.path());
        let out = worker.output().unwrap();
        assert_eq!(out.status.code(), Some(1));
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(stderr.starts_with("fibo: host.log: "), !log_available);
        assert_eq!(
            stderr.lines().last(),
            Some("fibo: Unrecognized relay address bad address")
        );

        // Close the read end before spawn so the error cannot race the host's exit.
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let status = worker.stderr(writer).status().unwrap();
        assert_eq!(status.code(), Some(1), "log_available={log_available}");
        if log_available {
            assert!(!std::fs::read_to_string(log).unwrap().contains("panic:"));
        }
    }
}

#[test]
fn cli_renders_english_via_env_and_saved_preference_without_cjk() {
    let tmp = TempDir::new("en");

    for env_pair in [("MOORING_LANG", "en"), ("FIBO_LANG", "en")] {
        for (args, expected) in [
            (&["--help"][..], "Terminals: state, Agent, tab"),
            (&["--help", "--all"][..], "List terminals"),
            (&["--skill"][..], "# Driving Fibo Terminals"),
            (&["--skill", "plugins"][..], "# Customizing Fibo"),
            (&["--skill", "session"][..], "fibo todo list"),
            (&["plugins", "--help"][..], "Check whether plugins load"),
            (&["setup"][..], "the packaged app"),
            (&["hooks", "status", "--agent", "claude"][..], "claude"),
        ] {
            let (ok, stdout, stderr) = run_cli(tmp.path(), &[env_pair], args);
            assert!(ok, "{env_pair:?} {args:?} failed: {stderr}");
            assert!(
                stdout.contains(expected),
                "{env_pair:?} {args:?} missing {expected:?}:\n{stdout}"
            );
            assert!(
                !has_cjk(&stdout) && !has_cjk(&stderr),
                "{env_pair:?} {args:?} leaked CJK:\nstdout={stdout}\nstderr={stderr}"
            );
        }

        let (ok, _stdout, stderr) = run_cli(tmp.path(), &[env_pair], &["nonexistent-cmd"]);
        assert!(!ok);
        assert!(
            stderr.contains("unknown command: nonexistent-cmd"),
            "{stderr}"
        );
        assert!(!has_cjk(&stderr), "error leaked CJK:\n{stderr}");
    }

    // Saved `~/.config/fibo/language = en` selects English without env vars.
    let cfg = tmp.path().join(".config/fibo");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join("language"), "en\n").unwrap();
    let (ok, stdout, stderr) = run_cli(tmp.path(), &[], &["--help"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Terminals: state, Agent, tab"), "{stdout}");
    assert!(!has_cjk(&stdout), "{stdout}");

    // A source build without a saved choice follows the same system language as the app.
    let fresh_home = TempDir::new("zh");
    let (ok, stdout, _stderr) = run_cli(fresh_home.path(), &[], &["--help"]);
    assert!(ok);
    let expected = match fibo_core::i18n::system(&fibo_platform::desktop::preferred_languages()) {
        fibo_core::i18n::Lang::Zh => "终端列表",
        fibo_core::i18n::Lang::En => "Terminals: state, Agent, tab",
    };
    assert!(stdout.contains(expected), "{stdout}");
}

#[test]
fn explain_translates_the_rule_name_and_the_reason_below_its_heading() {
    let tmp = TempDir::new("explain");
    let screen = tmp.path().join("screen.txt");
    for text in [
        "Do you want to proceed?\n❯ 1. Yes\n  2. No\n",
        "$ ls\nsrc\n$ ",
    ] {
        std::fs::write(&screen, text).unwrap();
        for json in [false, true] {
            let mut args = vec![
                "explain",
                "--file",
                screen.to_str().unwrap(),
                "--agent",
                "claude",
            ];
            if json {
                args.push("--json");
            }
            let (ok, out, err) = run_cli(tmp.path(), &[("MOORING_LANG", "en")], &args);
            assert!(ok, "{err}");
            assert!(!has_cjk(&out), "explain leaked Chinese: {out}");
            assert!(
                out.contains(if json { "\"state\"" } else { "State:" }),
                "{out}"
            );
        }
    }
}
