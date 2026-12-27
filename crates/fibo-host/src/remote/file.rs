//! `file`: one file of a conversation's repository, for the phone's preview of a file a chat
//! names: Markdown, text and source, and common pictures. Full role only, like `diff`'s
//! patches. The boundary is the git repository holding the terminal's folder
//! (`terminal_cwd`), or that folder when it is in none, never one the phone names; the file
//! is where its path leads once links are followed, so a link inside the folder that points
//! out of it (a key, say) is refused like a path that is outside to begin with.
//!
//! What kind it is goes by a list of names that can be read, never of those that cannot, and
//! then by its bytes. Files that keep secrets are refused by name, and a secret in one that
//! is shown is hidden (`redact`). docs/decisions/2026-11-27-phone-file-link-preview.md.
use super::shrink::shrink;
use base64::Engine;
use fibo_host::redact::redact;
use fibo_host::tool_text::bytes_word;
use fibo_remote::protocol::{self as rp, FileRead};
use serde_json::{json, Value};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// Read at most this much text: escaped as JSON it still fits one protocol line.
const MOST: usize = 128 * 1024;
/// Read past the cut, so a secret lying across it is still recognized.
const PAST: usize = 8 * 1024;
/// A picture's bytes that fit one line as base64, with room for its path.
const MOST_PICTURE: usize = (rp::MAX_LINE - 32 * 1024) / 4 * 3;
/// A larger picture is not even made smaller.
const MOST_READ: u64 = 32 << 20;

const MARKDOWN: &[&str] = &["md", "markdown"];
const PICTURES: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];
/// Shown as written. The phone's list is `TEXT` in mobile/src/ui/md/filelink.ts.
const TEXT: &[&str] = &[
    "txt",
    "log",
    "csv",
    "tsv",
    "diff",
    "patch",
    "rst",
    "adoc",
    "tex",
    "mdx",
    "rs",
    "toml",
    "lock",
    "js",
    "jsx",
    "mjs",
    "cjs",
    "ts",
    "tsx",
    "mts",
    "cts",
    "json",
    "jsonl",
    "json5",
    "jsonc",
    "html",
    "htm",
    "css",
    "scss",
    "sass",
    "less",
    "vue",
    "svelte",
    "astro",
    "svg",
    "xml",
    "xsl",
    "yaml",
    "yml",
    "ini",
    "cfg",
    "conf",
    "properties",
    "plist",
    "py",
    "pyi",
    "ipynb",
    "rb",
    "php",
    "pl",
    "lua",
    "go",
    "java",
    "kt",
    "kts",
    "swift",
    "m",
    "mm",
    "c",
    "h",
    "cc",
    "cpp",
    "cxx",
    "hpp",
    "hh",
    "cs",
    "fs",
    "scala",
    "clj",
    "ex",
    "exs",
    "erl",
    "hs",
    "ml",
    "zig",
    "nim",
    "dart",
    "r",
    "jl",
    "sh",
    "bash",
    "zsh",
    "fish",
    "ps1",
    "bat",
    "cmd",
    "sql",
    "graphql",
    "gql",
    "proto",
    "prisma",
    "tf",
    "gradle",
    "cmake",
    "mk",
    "metal",
    "glsl",
    "wgsl",
];
/// Files without an extension that say what they are.
const NAMED: &[&str] = &[
    "readme",
    "license",
    "licence",
    "copying",
    "notice",
    "changelog",
    "authors",
    "contributing",
    "makefile",
    "gnumakefile",
    "dockerfile",
    "containerfile",
    "justfile",
    "procfile",
    "gemfile",
    "rakefile",
    "podfile",
    "brewfile",
    "codeowners",
    ".gitignore",
    ".gitattributes",
    ".gitmodules",
    ".editorconfig",
    ".dockerignore",
];
/// Hidden folders of a repository that hold what people read. Any other one is a program's own.
const OPEN_DIRS: &[&str] = &[".github", ".gitlab", ".vscode", ".husky", ".circleci"];
/// Folders whose every file may be a key, at home or anywhere.
const SECRET_DIRS: &[&str] = &[".ssh", ".aws", ".gnupg", ".kube", ".docker", ".azure"];
/// In the name of a file of settings or data these mean it holds one; in a program's source
/// (`token.rs`, `password.tsx`) they are only what it is about.
const SECRET_WORDS: &[&str] = &[
    "secret",
    "credential",
    "password",
    "passwd",
    "token",
    "apikey",
    "api_key",
    "api-key",
    "private_key",
    "private-key",
    "service_account",
    "service-account",
    "serviceaccount",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "kubeconfig",
    "keystore",
];
const DATA: &[&str] = &[
    "",
    "json",
    "jsonl",
    "json5",
    "jsonc",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "xml",
    "properties",
    "plist",
    "csv",
    "tsv",
    "sql",
    "log",
    "tf",
];
const SECRET_EXTENSIONS: &[&str] = &[
    "env", "pem", "key", "p8", "p12", "pfx", "jks", "keystore", "kdbx", "asc", "gpg", "ppk",
    "ovpn", "tfvars", "tfstate",
];
const SECRET_NAMES: &[&str] = &[
    ".envrc",
    ".netrc",
    "_netrc",
    ".npmrc",
    ".pypirc",
    ".pgpass",
    ".htpasswd",
    ".git-credentials",
    ".vault-token",
    "auth.json",
];

pub(super) fn file(socket: &Path, request: &Value) -> io::Result<Value> {
    let (terminal, path) = (
        super::text(request, "terminal")?,
        super::text(request, "path")?,
    );
    let w = super::held::workspace(socket)?;
    let term = (w.terminals.iter().find(|x| x.id == terminal))
        .ok_or_else(|| io::Error::other(t!("终端不存在")))?;
    // The phone's card can lag behind a terminal changing conversations.
    if request.get("session").is_some() {
        let session = super::text(request, "session")?;
        if w.current_agent(terminal).is_none_or(|s| s.id != session) {
            return Err(io::Error::other(t!(
                "终端中的对话或轮次已变，请看一下再操作"
            )));
        }
    }
    let (full, kind) = resolve(Path::new(&w.terminal_cwd(term)), path)?;
    Ok(json!(read(&full, kind)?))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Markdown,
    /// `txt`: any text, whatever its encoding looks like.
    Plain,
    Source,
    Picture,
}

fn extension(path: &Path) -> String {
    (path.extension().and_then(|e| e.to_str()))
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn name(path: &Path) -> String {
    (path.file_name().map(|n| n.to_string_lossy().to_lowercase())).unwrap_or_default()
}

fn kind_of(path: &Path) -> Option<Kind> {
    let ext = extension(path);
    let ext = ext.as_str();
    if MARKDOWN.contains(&ext) {
        Some(Kind::Markdown)
    } else if ext == "txt" {
        Some(Kind::Plain)
    } else if PICTURES.contains(&ext) {
        Some(Kind::Picture)
    } else if TEXT.contains(&ext) || NAMED.contains(&name(path).as_str()) {
        Some(Kind::Source)
    } else {
        None
    }
}

/// Whether a file by this name keeps passwords or keys: `.env` and its kin, keys and
/// certificates, a CLI's saved login, settings that say so in their name.
pub(super) fn is_secret(path: &Path) -> bool {
    let (name, ext) = (name(path), extension(path));
    let dirs = path.parent().into_iter().flat_map(Path::components);
    name.starts_with(".env")
        || SECRET_NAMES.contains(&name.as_str())
        || SECRET_EXTENSIONS.contains(&ext.as_str())
        || DATA.contains(&ext.as_str()) && SECRET_WORDS.iter().any(|w| name.contains(w))
        || dirs.into_iter().any(|d| {
            let d = d.as_os_str().to_string_lossy().to_lowercase();
            SECRET_DIRS.contains(&d.as_str())
        })
}

/// Inside a hidden folder of the repository (`.git`, a program's own state), or a hidden
/// file that is not one people read.
fn is_private(inside: &Path) -> bool {
    let folders = inside.parent().into_iter().flat_map(Path::components);
    let mut folders = folders.map(|d| d.as_os_str().to_string_lossy().to_lowercase());
    folders.any(|d| d.starts_with('.') && !OPEN_DIRS.contains(&d.as_str()))
        || name(inside).starts_with('.') && !NAMED.contains(&name(inside).as_str())
}

/// The repository holding `cwd` (the nearest folder with a `.git`), else `cwd` itself: an Agent
/// that `cd`s into `mobile/` still links the repository's `docs/plan.md`.
fn boundary(cwd: &Path) -> PathBuf {
    (cwd.ancestors().find(|d| d.join(".git").exists()))
        .unwrap_or(cwd)
        .to_path_buf()
}

/// Where `path` (absolute, `~/…`, from `cwd`, or from its repository) really is, and what it
/// is; refused unless it is a file that can be shown inside `cwd`'s repository ([`boundary`]).
fn resolve(cwd: &Path, path: &str) -> io::Result<(PathBuf, Kind)> {
    let outside = || io::Error::other(t!("这个文件不在会话所在的仓库里"));
    let missing = || io::Error::other(t!("文件不存在"));
    let path = path.trim();
    let relative = Path::new(path).is_relative() && !path.starts_with('~');
    let cwd = std::fs::canonicalize(cwd).map_err(|_| io::Error::other(t!("目录不存在")))?;
    let root = boundary(&cwd);
    let named = match relative {
        true => cwd.join(path),
        false => super::dirs::expand_exact(path)?,
    };
    let full = std::fs::canonicalize(&named)
        // Agents write paths from the repository's top wherever they stand in it.
        .or_else(|e| match relative {
            true => std::fs::canonicalize(root.join(path)),
            false => Err(e),
        })
        .map_err(|_| missing())?;
    if !full.starts_with(&root) {
        return Err(outside());
    }
    let kind = kind_of(&full);
    // Markdown and `.txt` keep the rule they came with; what was added since is held to more.
    if !matches!(kind, Some(Kind::Markdown | Kind::Plain)) {
        let inside = full.strip_prefix(&root).unwrap_or(&full);
        if is_secret(inside) || is_private(inside) {
            return Err(io::Error::other(t!("可能有密码或密钥，手机上不显示")));
        }
    }
    let kind = kind.ok_or_else(|| io::Error::other(t!("手机上只能看文本、代码和图片文件")))?;
    if !full.is_file() {
        return Err(missing());
    }
    Ok((full, kind))
}

fn read(full: &Path, kind: Kind) -> io::Result<FileRead> {
    let path = full.to_string_lossy().into_owned();
    if kind == Kind::Picture {
        return picture(full, path);
    }
    let bytes = start(full, (MOST + PAST) as u64)?;
    if bytes.contains(&0) || kind == Kind::Source && !reads_as_text(&bytes) {
        return Err(io::Error::other(t!("这个文件不是文本")));
    }
    let more = bytes.len() == MOST + PAST;
    let text = String::from_utf8_lossy(&bytes);
    // Before the cut: half a secret is one too.
    let mut text = redact(&text).into_owned();
    let cut = more || text.len() > MOST;
    if cut {
        text.truncate(text.floor_char_boundary(MOST));
    }
    Ok(FileRead {
        path,
        text,
        markdown: kind == Kind::Markdown,
        truncated: cut,
        ..Default::default()
    })
}

fn unreadable(e: io::Error) -> io::Error {
    io::Error::other(t!("读不了这个文件：{e}", e))
}

/// At most `most` bytes of it.
fn start(full: &Path, most: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(full)
        .and_then(|f| f.take(most).read_to_end(&mut bytes))
        .map_err(unreadable)?;
    Ok(bytes)
}

/// Whether bytes without a NUL are still something to read: no picture or document whose name
/// says otherwise, and hardly anything that is no character.
fn reads_as_text(bytes: &[u8]) -> bool {
    if fibo_host::pictures::kind(bytes).is_some() || bytes.starts_with(b"%PDF") {
        return false;
    }
    let text = String::from_utf8_lossy(bytes);
    let (mut all, mut odd) = (0usize, 0usize);
    for c in text.chars() {
        all += 1;
        let control = c.is_control() && !matches!(c, '\n' | '\r' | '\t' | '\u{c}' | '\u{1b}');
        odd += usize::from(control || c == char::REPLACEMENT_CHARACTER);
    }
    odd * 20 <= all
}

fn picture(full: &Path, path: String) -> io::Result<FileRead> {
    let len = std::fs::metadata(full).map_err(unreadable)?.len();
    let too_large = || {
        let size = bytes_word(len);
        io::Error::other(t!("这张图片有 {size}，太大，手机收不了", size))
    };
    if len > MOST_READ {
        return Err(too_large());
    }
    let bytes = start(full, MOST_READ)?;
    let kind = fibo_host::pictures::kind(&bytes)
        .ok_or_else(|| io::Error::other(t!("这个文件不是图片")))?;
    let (bytes, kind, shrunk) = if bytes.len() <= MOST_PICTURE {
        (bytes, kind, false)
    } else {
        let small = shrink(&bytes, kind, MOST_PICTURE).ok_or_else(too_large)?;
        (small, "jpg", true)
    };
    let mime = if kind == "jpg" { "jpeg" } else { kind };
    Ok(FileRead {
        path,
        image: Some(base64::engine::general_purpose::STANDARD.encode(bytes)),
        mime: Some(format!("image/{mime}")),
        shrunk,
        ..Default::default()
    })
}

#[cfg(test)]
#[path = "file_tests.rs"]
mod tests;
