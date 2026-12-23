use super::*;

fn folder() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fibo-file-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(dir.join("project/docs")).unwrap();
    std::fs::write(dir.join("project/docs/plan.md"), "# Plan\n").unwrap();
    std::fs::write(dir.join("project/notes.txt"), "notes").unwrap();
    std::fs::write(dir.join("project/main.rs"), "fn main() {}").unwrap();
    std::fs::write(dir.join("secret.md"), "key").unwrap();
    dir
}

fn why(cwd: &Path, path: &str) -> String {
    resolve(cwd, path).unwrap_err().to_string()
}

#[test]
fn a_file_outside_the_sessions_project_is_refused() {
    let dir = folder();
    let root = dir.join("project");
    let (full, kind) = resolve(&root, "docs/plan.md").unwrap();
    assert!(kind == Kind::Markdown && full.ends_with("project/docs/plan.md"));
    let abs = root.join("notes.txt");
    assert_eq!(
        resolve(&root, abs.to_str().unwrap()).unwrap().1,
        Kind::Plain
    );
    assert_eq!(resolve(&root, "main.rs").unwrap().1, Kind::Source);
    // Out of the folder by `..`, by an absolute path, and by a link inside it, whatever its kind.
    let out = t!("这个文件不在会话所在的仓库里");
    std::fs::write(dir.join("shot.png"), b"\x89PNG").unwrap();
    std::fs::write(dir.join("other.rs"), "fn x() {}").unwrap();
    for name in ["secret.md", "shot.png", "other.rs"] {
        let there = dir.join(name);
        assert_eq!(why(&root, &format!("../{name}")), out, "{name}");
        assert_eq!(why(&root, there.to_str().unwrap()), out, "{name}");
        #[cfg(unix)]
        {
            let link = format!("docs/link-{name}");
            std::os::unix::fs::symlink(&there, root.join(&link)).unwrap();
            assert_eq!(why(&root, &link), out, "{name}");
        }
    }
    // In a repository, a terminal in a subfolder still reaches the rest of it, not past it.
    std::fs::create_dir_all(root.join(".git")).unwrap();
    let mobile = root.join("mobile");
    std::fs::create_dir_all(&mobile).unwrap();
    assert!(resolve(&mobile, "../docs/plan.md").is_ok());
    assert_eq!(why(&mobile, "../../secret.md"), out);
    // And a path written from the repository's top is found from the subfolder.
    assert!(resolve(&mobile, "docs/plan.md")
        .unwrap()
        .0
        .ends_with("project/docs/plan.md"));
    assert_eq!(why(&mobile, "docs/../../secret.md"), out);
    assert_eq!(why(&root, "missing.md"), t!("文件不存在"));
    std::fs::create_dir_all(root.join("folder.rs")).unwrap();
    assert_eq!(why(&root, "folder.rs"), t!("文件不存在"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn files_that_keep_secrets_and_kinds_not_shown_are_refused() {
    let dir = folder();
    let root = dir.join("project");
    let secret = t!("可能有密码或密钥，手机上不显示");
    for name in [
        ".env",
        ".env.local",
        ".env.json",
        "prod.env",
        ".npmrc",
        ".netrc",
        "auth.json",
        "server.pem",
        "id_rsa",
        "id_ed25519",
        "deploy.key",
        "Credentials.json",
        "secrets.yaml",
        "api-key.toml",
        "service-account.json",
        "prod.tfvars",
        ".ssh/config.json",
        ".git/config.json",
        ".codex/state.json",
        "sub/.aws/shot.png",
        ".hidden.json",
    ] {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "x").unwrap();
        assert_eq!(why(&root, name), secret, "{name}");
    }
    // The name that counts is the one a link leads to.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join(".env"), root.join("safe.rs")).unwrap();
        assert_eq!(why(&root, "safe.rs"), secret);
    }
    for name in ["report.pdf", "app.zip", "movie.mp4", "data.sqlite", "tool"] {
        std::fs::write(root.join(name), "x").unwrap();
        assert_eq!(
            why(&root, name),
            t!("手机上只能看文本、代码和图片文件"),
            "{name}"
        );
    }
    for name in [
        "token.rs",
        "password.tsx",
        "package.json",
        "index.html",
        "Makefile",
        ".gitignore",
        ".github/ci.yml",
        "Shot.PNG",
    ] {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "x").unwrap();
        assert!(resolve(&root, name).is_ok(), "{name}: {}", why(&root, name));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_long_file_is_cut_and_a_binary_one_refused_by_its_bytes() {
    let dir = folder();
    let long = dir.join("project/long.txt");
    std::fs::write(&long, "a".repeat(MOST + 10)).unwrap();
    let read_as = |kind| read(&long, kind);
    let got = read_as(Kind::Plain).unwrap();
    assert!(got.truncated && got.text.len() == MOST);
    std::fs::write(&long, "中".repeat(MOST)).unwrap();
    let got = read_as(Kind::Source).unwrap();
    assert!(got.truncated && got.text.len() <= MOST && !got.text.contains('\u{fffd}'));
    let notes = read(&dir.join("project/notes.txt"), Kind::Plain).unwrap();
    assert_eq!((notes.text.as_str(), notes.truncated), ("notes", false));
    let not_text = t!("这个文件不是文本");
    for bytes in [
        b"a\0b".to_vec(),
        b"%PDF-1.7\nno nul here".to_vec(),
        b"GIF89a no nul here".to_vec(),
        (0..2000u32).map(|i| (i % 255 + 1) as u8).collect(),
    ] {
        std::fs::write(&long, &bytes).unwrap();
        let why = read_as(Kind::Source).unwrap_err().to_string();
        assert_eq!(why, not_text, "{bytes:?}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_secret_in_a_file_that_is_shown_is_hidden_even_across_the_cut() {
    let dir = folder();
    let path = dir.join("project/main.rs");
    let secret = "ghp_0123456789abcdefghijklmnopqrstuv";
    for before in [0, MOST - 10] {
        std::fs::write(&path, format!("{}\n{secret}\nend", "x".repeat(before))).unwrap();
        let got = read(&path, Kind::Source).unwrap();
        assert!(!got.text.contains("ghp_"), "at {before}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_picture_comes_as_its_bytes_and_only_if_it_is_one() {
    let dir = folder();
    let path = dir.join("project/shot.png");
    let bytes = b"\x89PNG\r\n\x1a\nrest";
    std::fs::write(&path, bytes).unwrap();
    let got = read(&path, Kind::Picture).unwrap();
    let sent = base64::engine::general_purpose::STANDARD
        .decode(got.image.unwrap())
        .unwrap();
    assert_eq!(sent, bytes);
    assert_eq!(got.mime.as_deref(), Some("image/png"));
    assert!(got.text.is_empty() && !got.shrunk);
    // By its bytes, not its name: a key called .png is not sent, a JPEG called .png is one.
    std::fs::write(&path, "PRIVATE").unwrap();
    assert_eq!(
        read(&path, Kind::Picture).unwrap_err().to_string(),
        t!("这个文件不是图片")
    );
    std::fs::write(&path, b"\xff\xd8\xff\xe0rest").unwrap();
    let got = read(&path, Kind::Picture).unwrap();
    assert_eq!(got.mime.as_deref(), Some("image/jpeg"));
    // The largest one sent as it is still fits a line.
    let mut most = bytes.to_vec();
    most.resize(MOST_PICTURE, 7);
    std::fs::write(&path, &most).unwrap();
    let line = json!({ "id": u64::MAX, "ok": read(&path, Kind::Picture).unwrap() }).to_string();
    assert!(line.len() < rp::MAX_LINE, "{}", line.len());
    // Past that and not to be made smaller (its rest is no picture): said so, with its size.
    most.resize(MOST_PICTURE + 1, 7);
    std::fs::write(&path, &most).unwrap();
    let why = read(&path, Kind::Picture).unwrap_err().to_string();
    assert!(why.contains("KB") && why.contains("太大"), "{why}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A real screenshot is often several megabytes: noise is the worst there is.
#[cfg(target_os = "macos")]
#[test]
fn a_picture_too_large_for_a_line_comes_smaller() {
    let dir = folder();
    let (w, h) = (1600u32, 1000u32);
    let size = 54 + w * h * 3;
    let mut bmp = b"BM".to_vec();
    for n in [size, 0, 54, 40, w, h] {
        bmp.extend(n.to_le_bytes());
    }
    bmp.extend([1, 0, 24, 0]);
    bmp.resize(54, 0);
    let mut x = 1u32;
    bmp.extend((54..size).map(|_| {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (x >> 24) as u8
    }));
    let from = dir.join("noise.bmp");
    std::fs::write(&from, bmp).unwrap();
    let path = dir.join("project/shot.png");
    let made = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "png"])
        .arg(&from)
        .arg("--out")
        .arg(&path)
        .output()
        .unwrap();
    assert!(made.status.success());
    assert!(std::fs::metadata(&path).unwrap().len() > rp::MAX_LINE as u64);
    let got = read(&path, Kind::Picture).unwrap();
    assert!(got.shrunk && got.mime.as_deref() == Some("image/jpeg"));
    let sent = base64::engine::general_purpose::STANDARD
        .decode(got.image.unwrap())
        .unwrap();
    assert!(sent.len() <= MOST_PICTURE);
    assert_eq!(fibo_host::pictures::kind(&sent), Some("jpg"));
    std::fs::remove_dir_all(&dir).unwrap();
}
