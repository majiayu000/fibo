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
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("MOORING_LANG")
        .env_remove("FIBO_LANG");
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

#[test]
fn plugin_index_check_keeps_its_stdout_stderr_and_exit_status() {
    let tmp = TempDir::new("plugin-index");
    let index = tmp.path().join("index.json");
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_fibo"))
            .args(["plugins", "index"])
            .arg(tmp.path())
            .arg("--check")
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .env_remove("XDG_CONFIG_HOME")
            .env("MOORING_LANG", "en")
            .env("FIBO_LANG", "en")
            .output()
            .expect("spawn fibo plugins index --check")
    };

    let stale = "{}";
    std::fs::write(&index, stale).unwrap();
    let out = run();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    let stderr = String::from_utf8(out.stderr).unwrap();
    let expected = format!("{} is out of date", index.display());
    assert_eq!(stderr.lines().collect::<Vec<_>>(), [expected.as_str()]);
    assert_eq!(std::fs::read_to_string(&index).unwrap(), stale);

    let current = fibo_core::market::render(&fibo_core::market::index_of(tmp.path()).unwrap());
    std::fs::write(&index, &current).unwrap();
    let out = run();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    let expected = format!("{} is up to date (unsigned)", index.display());
    assert_eq!(stdout.lines().collect::<Vec<_>>(), [expected.as_str()]);
    assert_eq!(std::fs::read_to_string(&index).unwrap(), current);
}
