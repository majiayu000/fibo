//! The window speaks English to a reader who chose it (src/i18n.rs). Two checks:
//!
//! - `every_key_has_english`: each `t!("…")` and `tk!("…")` in the code has an entry in
//!   `locales/en/*.toml`, naming the same `{placeholders}`; no two tables disagree on a key,
//!   and no entry is left over from a string the code no longer has.
//! - `chinese_left_only_goes_down`: string literals with Chinese in them that are neither
//!   `t!` nor `not_ui!` are counted per file against `tests/i18n-baseline.txt`. A file may not
//!   gain one, nor a new file appear; after converting, `MOORING_GUARD_UPDATE=1 cargo test -p
//!   fibo-core --test i18n` lowers the numbers (it never raises one or adds a file).
//!
//! Text for logs and panics (`eprintln!`, `log::warn!`, `panic!`, `.expect(`…) is for us,
//! not the reader, and is not counted.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Where user-facing words are written.
const DIRS: &[&str] = &[
    "crates/fibo-app/src",
    "crates/fibo-core/src",
    "crates/fibo-core/types/src",
    "crates/fibo-platform/src",
    "crates/fibo-remote/src",
];
/// Crates below `fibo-core` that use inline `bi!` / `bi_fmt!` / `bi_pair!` helpers.
const BI_DIRS: &[&str] = &["crates/fibo-platform/src", "crates/fibo-remote/src"];
/// Where `t!(…)` and `tk!(…)` keys may live (`fibo-host` also translates CLI text).
const KEY_DIRS: &[&str] = &[
    "crates/fibo-app/src",
    "crates/fibo-core/src",
    "crates/fibo-host/src",
];
/// Calls whose text is for developers.
const LOGS: &[&str] = &[
    "eprintln!",
    "println!",
    // The `log` macros (docs/decisions/2026-12-16-logging.md), written `log::warn!(…)`.
    "error!",
    "warn!",
    "info!",
    "debug!",
    "trace!",
    "eprint!",
    "print!",
    "panic!",
    "unreachable!",
    "todo!",
    "expect",
    "debug_assert!",
    "assert!",
    "assert_eq!",
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Tests, screenshot fixtures and evidence runs build their own text on purpose.
fn fixture(rel: &str) -> bool {
    rel.contains("/tests/")
        || rel.ends_with("tests.rs")
        || rel.contains("_evidence")
        || rel.contains("/harness")
        || rel.contains("/workbench/visual")
}

fn sources(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            sources(root, &p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            let rel = p
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if !fixture(&rel) {
                out.push((rel, std::fs::read_to_string(&p).unwrap()));
            }
        }
    }
}

fn sources_in(dirs: &[&str]) -> Vec<(String, String)> {
    let root = root();
    let mut out = vec![];
    for d in dirs {
        sources(&root, &root.join(d), &mut out);
    }
    out.sort();
    out
}

fn all_sources() -> Vec<(String, String)> {
    sources_in(DIRS)
}

/// A string literal: its value, its line, char offsets in `code(text)`, and the call it is
/// the first argument of (`t!`, `format!`, `expect`…), if any.
struct Lit {
    value: String,
    line: usize,
    call: String,
    start: usize,
    end: usize,
}

fn cjk(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ffef}')
    })
}

fn ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The code before an inline `#[cfg(test)]` or `#[cfg(all(test, …))]` `mod … {`, which in
/// this codebase runs to the end of its file; a `mod x;` declaration is kept going past.
fn code(text: &str) -> &str {
    let mut from = 0;
    while let Some(i) = text[from..].find("#[cfg(") {
        let at = from + i;
        let Some(close) = text[at..].find(")]") else {
            break;
        };
        let attr = text[at + 6..at + close].trim();
        let is_test = attr == "test"
            || (attr.starts_with("all(")
                && attr
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|tok| tok == "test"));
        let after = at + close + 2;
        if is_test {
            let rest = text[after..].trim_start();
            let inline = rest
                .strip_prefix("mod ")
                .and_then(|r| r.find(['{', ';']).map(|j| r.as_bytes()[j] == b'{'))
                .unwrap_or(false);
            if inline {
                return &text[..at];
            }
        }
        from = after;
    }
    text
}

/// The string literals of a Rust file, comments and char literals skipped.
fn literals(text: &str) -> Vec<Lit> {
    let s: Vec<char> = code(text).chars().collect();
    let mut out = vec![];
    let (mut i, mut line) = (0, 1);
    while i < s.len() {
        let c = s[i];
        if c == '\n' {
            line += 1;
            i += 1;
        } else if c == '/' && s.get(i + 1) == Some(&'/') {
            while i < s.len() && s[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && s.get(i + 1) == Some(&'*') {
            let mut depth = 0;
            while i < s.len() {
                if s[i] == '/' && s.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if s[i] == '*' && s.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    line += usize::from(s[i] == '\n');
                    i += 1;
                }
            }
        } else if c == '\'' {
            // A char literal ('a', '中', '\n', '\u{1F600}'), or a lifetime ('a).
            if s.get(i + 1) == Some(&'\\') {
                i += 2;
                while i < s.len() && s[i] != '\'' {
                    i += 1;
                }
                i += 1;
            } else if s.get(i + 2) == Some(&'\'') {
                i += 3;
            } else {
                i += 1;
            }
        } else if c == '"' || (matches!(c, 'r' | 'b' | 'c') && (i == 0 || !ident(s[i - 1]))) {
            // Prefixes: r"…", r#"…"#, b"…", br"…", c"…".
            let start = i;
            let mut j = i;
            while j < s.len() && matches!(s[j], 'r' | 'b' | 'c') && j - i < 2 {
                j += 1;
            }
            let raw = s[i..j].contains(&'r');
            let mut hashes = 0;
            while raw && s.get(j) == Some(&'#') {
                hashes += 1;
                j += 1;
            }
            if s.get(j) != Some(&'"') {
                // An identifier starting with r, b or c.
                while i < s.len() && ident(s[i]) {
                    i += 1;
                }
                continue;
            }
            let at = line;
            j += 1;
            let mut value = String::new();
            while let Some(&ch) = s.get(j) {
                if ch == '"'
                    && s[j + 1..]
                        .iter()
                        .take(hashes)
                        .filter(|h| **h == '#')
                        .count()
                        == hashes
                {
                    j += 1 + hashes;
                    break;
                }
                if ch == '\n' {
                    line += 1;
                }
                if ch == '\\' && !raw {
                    j += 1;
                    match s.get(j) {
                        Some('n') => value.push('\n'),
                        Some('t') => value.push('\t'),
                        Some('r') => value.push('\r'),
                        Some('0') => value.push('\0'),
                        Some('u') => {
                            let end = s[j..].iter().position(|c| *c == '}').unwrap_or(0) + j;
                            let hex: String = s[j + 2..end].iter().collect();
                            if let Some(c) =
                                u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
                            {
                                value.push(c);
                            }
                            j = end;
                        }
                        Some('\n') => {
                            line += 1;
                            while s.get(j + 1).is_some_and(|c| c.is_whitespace()) {
                                line += usize::from(s[j + 1] == '\n');
                                j += 1;
                            }
                        }
                        Some(&other) => value.push(other),
                        None => break,
                    }
                    j += 1;
                    continue;
                }
                value.push(ch);
                j += 1;
            }
            out.push(Lit {
                value,
                line: at,
                call: call_before(&s[..start]),
                start,
                end: j,
            });
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// `t!` for `t!(` right before a literal, `expect` for `.expect(`; empty otherwise.
fn call_before(before: &[char]) -> String {
    let mut k = before.len();
    while k > 0 && before[k - 1].is_whitespace() {
        k -= 1;
    }
    if k == 0 || before[k - 1] != '(' {
        return String::new();
    }
    k -= 1;
    while k > 0 && before[k - 1].is_whitespace() {
        k -= 1;
    }
    let end = k;
    if k > 0 && before[k - 1] == '!' {
        k -= 1;
    }
    while k > 0 && ident(before[k - 1]) {
        k -= 1;
    }
    before[k..end].iter().collect()
}

fn is_bi_call(call: &str) -> bool {
    matches!(call, "bi!" | "bi_fmt!" | "bi_pair!")
}

fn is_bi_dir(rel: &str) -> bool {
    BI_DIRS.iter().any(|dir| rel.starts_with(dir))
}

fn counted(rel: &str, lit: &Lit) -> bool {
    cjk(&lit.value)
        && !matches!(lit.call.as_str(), "t!" | "tk!" | "not_ui!")
        && !(is_bi_dir(rel) && is_bi_call(&lit.call))
        && !LOGS.contains(&lit.call.as_str())
}

/// Checks whether the slice between two string literals is just a comma (whitespace and
/// comments allowed), proving the second literal is the second macro argument.
fn comma_between(chars: &[char], from: usize, to: usize) -> bool {
    let mut i = from;
    let mut commas = 0;
    while i < to {
        match chars[i] {
            c if c.is_whitespace() => i += 1,
            ',' => {
                commas += 1;
                i += 1;
            }
            '/' if chars.get(i + 1) == Some(&'/') => {
                while i < to && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                let mut depth = 0;
                while i < to {
                    if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                        depth += 1;
                        i += 2;
                    } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                        depth -= 1;
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
            }
            _ => return false,
        }
    }
    commas == 1
}

fn bilingual_problems(rel: &str, text: &str) -> Vec<String> {
    use fibo_core::i18n;
    let chars: Vec<char> = code(text).chars().collect();
    let lits = literals(text);
    let mut problems = vec![];
    for (idx, lit) in lits.iter().enumerate() {
        if !is_bi_call(&lit.call) {
            continue;
        }
        let Some(en) = lits
            .get(idx + 1)
            .filter(|next| comma_between(&chars, lit.end, next.start))
        else {
            problems.push(format!(
                "{rel}:{}: {} must take a string literal as its English argument",
                lit.line, lit.call
            ));
            continue;
        };
        if en.value.trim().is_empty() || cjk(&en.value) {
            problems.push(format!(
                "{rel}:{}: {} has no English: \"{}\"",
                lit.line,
                lit.call,
                en.value.escape_debug()
            ));
        }
        if lit.call == "bi_fmt!" {
            let (a, b): (BTreeSet<_>, BTreeSet<_>) = (
                i18n::placeholders(&lit.value).into_iter().collect(),
                i18n::placeholders(&en.value).into_iter().collect(),
            );
            if a != b {
                problems.push(format!(
                    "{rel}:{}: bi_fmt! names {a:?}, its English {b:?}",
                    lit.line
                ));
            }
        }
    }
    problems
}

#[test]
fn every_key_has_english() {
    use fibo_core::i18n;
    let mut problems = vec![];
    // The tables read, and agree with each other.
    let mut seen: BTreeMap<String, (String, &str)> = BTreeMap::new();
    for (file, rows) in i18n::files() {
        match rows {
            Err(line) => problems.push(format!("locales/en/{file}: cannot read {line}")),
            Ok(rows) => {
                for (k, v) in rows {
                    if let Some((other, at)) = seen.get(&k)
                        && *other != v
                    {
                        problems.push(format!(
                            "\"{k}\": {at} says \"{other}\", {file} says \"{v}\""
                        ));
                    }
                    let (a, b): (BTreeSet<_>, BTreeSet<_>) = (
                        i18n::placeholders(&k).into_iter().collect(),
                        i18n::placeholders(&v).into_iter().collect(),
                    );
                    if a != b {
                        problems.push(format!(
                            "locales/en/{file}: \"{k}\" names {a:?}, its English {b:?}"
                        ));
                    }
                    if v.trim().is_empty() || cjk(&v) {
                        problems.push(format!(
                            "locales/en/{file}: \"{k}\" has no English: \"{v}\""
                        ));
                    }
                    seen.insert(k, (v, file));
                }
            }
        }
    }
    let mut used = BTreeSet::new();
    for (rel, text) in sources_in(KEY_DIRS) {
        for lit in literals(&text) {
            if lit.call != "t!" && lit.call != "tk!" {
                continue;
            }
            if i18n::english(&lit.value).is_none() {
                problems.push(format!(
                    "{rel}:{}: no English for \"{}\" (add it to a locales/en/*.toml)",
                    lit.line,
                    lit.value.escape_debug()
                ));
            }
            used.insert(lit.value);
        }
    }
    // Official manifests are dynamic UI keys, translated when listed, not when signed.
    let plugins = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    for entry in std::fs::read_dir(plugins).unwrap().flatten() {
        let mut files = vec![entry.path().join("plugin.json")];
        files.extend(
            std::fs::read_dir(entry.path().join("themes"))
                .into_iter()
                .flatten()
                .flatten()
                .map(|f| f.path())
                .filter(|p| p.extension().is_some_and(|e| e == "json")),
        );
        for path in files.into_iter().filter(|p| p.is_file()) {
            let manifest: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            for key in ["name", "description"] {
                if let Some(words) = manifest[key].as_str().filter(|s| cjk(s)) {
                    if i18n::english(words).is_none() {
                        problems.push(format!("{}: no English for {key}", path.display()));
                    }
                    used.insert(words.to_owned());
                }
            }
        }
    }
    // Screen-rule names are displayed by explain; matching patterns stay untranslated.
    let screens = root().join("crates/fibo-host/src/agents/screen");
    for entry in std::fs::read_dir(screens).unwrap().flatten() {
        let path = entry.path();
        let rules: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for rule in rules["rules"].as_array().unwrap() {
            if let Some(words) = rule["name"].as_str().filter(|s| cjk(s)) {
                if i18n::english(words).is_none() {
                    problems.push(format!("{}: no English for rule name", path.display()));
                }
                used.insert(words.to_owned());
            }
        }
    }
    for (k, (_, file)) in &seen {
        if !used.contains(k) {
            problems.push(format!(
                "locales/en/{file}: \"{}\" is not used by any t!(…) (remove it)",
                k.escape_debug()
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

fn count() -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for (rel, text) in all_sources() {
        let n = literals(&text).iter().filter(|l| counted(&rel, l)).count();
        if n > 0 {
            out.insert(rel, n);
        }
    }
    out
}

#[test]
fn every_bilingual_pair_has_english() {
    let mut problems = vec![];
    for (rel, text) in sources_in(BI_DIRS) {
        problems.extend(bilingual_problems(&rel, &text));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn core_i18n_set_syncs_platform_and_types_language() {
    const NAME: &str = "core_i18n_set_syncs_platform_and_types_language";
    if std::env::var_os("FIBO_I18N_SYNC_CHILD").is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME, "--nocapture", "--test-threads=1"])
            .env("FIBO_I18N_SYNC_CHILD", "1")
            .env_remove("MOORING_LANG")
            .env_remove("FIBO_LANG")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && text.contains("1 passed"),
            "{text}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }
    use fibo_core::i18n::{self, Lang};
    assert!(!fibo_platform::i18n::is_english());
    assert!(!fibo_core_types::lang::is_english());
    i18n::set(Lang::En);
    assert!(fibo_platform::i18n::is_english());
    assert!(fibo_core_types::lang::is_english());
    i18n::set(Lang::Zh);
    assert!(!fibo_platform::i18n::is_english());
    assert!(!fibo_core_types::lang::is_english());
}

#[test]
fn chinese_left_only_goes_down() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/i18n-baseline.txt");
    let now = count();
    let base: BTreeMap<String, usize> = std::fs::read_to_string(&file)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let (k, n) = l.rsplit_once('\t')?;
            Some((k.to_owned(), n.parse().ok()?))
        })
        .collect();
    let mut grown = vec![];
    let mut lowered = base.clone();
    for (k, n) in &now {
        match base.get(k) {
            Some(b) if n > b => grown.push(format!("{k}: {b} → {n}")),
            Some(_) => {
                lowered.insert(k.clone(), *n);
            }
            None => grown.push(format!("{k}: new, {n}")),
        }
    }
    lowered.retain(|k, _| now.contains_key(k));
    let render = |m: &BTreeMap<String, usize>| {
        let total: usize = m.values().sum();
        format!(
            "# Chinese string literals in the window's code not yet wrapped in t!(…) or \
             not_ui!(…), per file ({total} in all). Only goes down: tests/i18n.rs.\n{}",
            m.iter()
                .map(|(k, n)| format!("{k}\t{n}\n"))
                .collect::<String>()
        )
    };
    // A missing baseline is written whole once (a reviewer sees the new file).
    if std::env::var_os("MOORING_GUARD_UPDATE").is_some() && !file.exists() {
        std::fs::write(&file, render(&now)).unwrap();
        return;
    }
    if std::env::var_os("MOORING_GUARD_UPDATE").is_some() && grown.is_empty() {
        std::fs::write(&file, render(&lowered)).unwrap();
        return;
    }
    assert!(
        grown.is_empty(),
        "Chinese text the window shows must go through t!(\"…\") with an English entry in \
         crates/fibo-core/locales/en/ (or not_ui!(\"…\") when it is data, not words):\n{}",
        grown.join("\n")
    );
    assert!(
        lowered == base,
        "fewer untranslated strings than tests/i18n-baseline.txt says; lower it with \
         MOORING_GUARD_UPDATE=1 cargo test -p fibo-core --test i18n"
    );
}

#[test]
fn the_scanner_reads_rust() {
    let text = r####"
// "注释"
/* "块" /* "嵌套" */ */
let a = t!("新建");
let b = t!( "{n} 个", n);
let c = format!("共 {} 个", x);
let d = 'x'; let e = '中'; fn f<'a>(x: &'a str) {}
let g = r#"原"始"#;
let h = "a\
         b\u{4e2d}";
eprintln!("日志");
x.expect("不会");
let i = not_ui!("数据");
#[cfg(test)]
mod tests { "测试" }
"####;
    let lits = literals(text);
    let got: Vec<(&str, &str)> = lits
        .iter()
        .map(|l| (l.value.as_str(), l.call.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("新建", "t!"),
            ("{n} 个", "t!"),
            ("共 {} 个", "format!"),
            ("原\"始", ""),
            ("ab中", ""),
            ("日志", "eprintln!"),
            ("不会", "expect"),
            ("数据", "not_ui!"),
        ]
    );
    assert_eq!(
        lits.iter()
            .filter(|l| counted("crates/fibo-app/src/demo.rs", l))
            .count(),
        3
    );
    assert_eq!(lits[4].line, 9);

    let cfg_all = "let a = \"中文\";\n#[cfg(all(test, unix))]\nmod tests { let b = \"测试\"; }\n";
    assert_eq!(
        literals(cfg_all)
            .iter()
            .map(|l| l.value.as_str())
            .collect::<Vec<_>>(),
        ["中文"]
    );

    let ok_bi = r#"
let a = bi!("只看", "View only");
let b = bi_fmt!("{what} 退出码 {code:?}", "{what} exited with {code:?}", code = 1);
const C: (&str, &str) = bi_pair!("访达", "Finder");
"#;
    assert_eq!(
        literals(ok_bi)
            .iter()
            .filter(|l| counted("crates/fibo-platform/src/x.rs", l))
            .count(),
        0
    );
    assert_eq!(
        literals(ok_bi)
            .iter()
            .filter(|l| counted("crates/fibo-app/src/x.rs", l))
            .count(),
        3,
        "bi! is only for crates below fibo-core"
    );
    assert!(bilingual_problems("crates/fibo-platform/src/x.rs", ok_bi).is_empty());

    let bad_bi = r#"
let a = bi!("只看", "还是中文");
let b = bi!("空", "");
let c = bi_fmt!("读不了 {key}", "Could not read {other}");
let d = bi!("缺英文", variable);
"#;
    assert_eq!(
        bilingual_problems("crates/fibo-platform/src/x.rs", bad_bi).len(),
        4
    );
}
