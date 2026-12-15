//! Bilingual user-facing messages in `fibo-platform` (Zh default, En via `set_english`
//! or `MOORING_LANG=en` / `FIBO_LANG=en`). One process-level language per test binary.
use std::path::Path;
use std::process::Command;

fn cjk(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ffef}')
    })
}

#[test]
fn platform_messages_follow_language_setting_and_env() {
    if let Ok(mode) = std::env::var("FIBO_PLATFORM_I18N_CHILD") {
        let missing = Path::new("/nonexistent/fibo-i18n-probe.app");
        let err =
            fibo_platform::app_bundle::info(missing, "CFBundleShortVersionString").unwrap_err();
        match mode.as_str() {
            "env-en" => {
                assert!(fibo_platform::i18n::is_english());
                assert!(!cjk(&err), "expected English error, got: {err}");
            }
            "env-zh" => {
                assert!(!fibo_platform::i18n::is_english());
                assert!(cjk(&err), "expected Chinese error, got: {err}");
            }
            other => panic!("unknown mode: {other}"),
        }
        return;
    }

    assert!(!fibo_platform::desktop::FILE_MANAGER.is_empty());
    assert!(!cjk(fibo_platform::desktop::FILE_MANAGER_EN));

    for (mode, envs) in [
        ("env-zh", vec![("MOORING_LANG", "zh")]),
        ("env-en", vec![("MOORING_LANG", "en")]),
        ("env-en", vec![("FIBO_LANG", "en")]),
    ] {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "platform_messages_follow_language_setting_and_env",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("FIBO_PLATFORM_I18N_CHILD", mode)
        .env_remove("MOORING_LANG")
        .env_remove("FIBO_LANG");
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "mode={mode}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let missing = Path::new("/nonexistent/fibo-i18n-probe.app");
    fibo_platform::i18n::set_english(false);
    let zh_info =
        fibo_platform::app_bundle::info(missing, "CFBundleShortVersionString").unwrap_err();
    assert!(cjk(&zh_info), "expected Chinese: {zh_info}");

    fibo_platform::i18n::set_english(true);
    let en_info =
        fibo_platform::app_bundle::info(missing, "CFBundleShortVersionString").unwrap_err();
    assert!(!cjk(&en_info), "expected English: {en_info}");

    #[cfg(unix)]
    {
        let dir = std::env::temp_dir().join(format!("fibo-platform-i18n-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink("b", dir.join("a")).unwrap();
        std::os::unix::fs::symlink("a", dir.join("b")).unwrap();

        fibo_platform::i18n::set_english(false);
        let zh_loop = fibo_platform::fs::replace_file(&dir.join("a"), b"x")
            .unwrap_err()
            .to_string();
        assert!(zh_loop.contains("符号链接层数太多"), "{zh_loop}");

        fibo_platform::i18n::set_english(true);
        let en_loop = fibo_platform::fs::replace_file(&dir.join("a"), b"x")
            .unwrap_err()
            .to_string();
        assert!(
            en_loop.contains("Too many levels of symbolic links"),
            "{en_loop}"
        );
        assert!(!cjk(&en_loop), "{en_loop}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    fibo_platform::i18n::set_english(false);
}
