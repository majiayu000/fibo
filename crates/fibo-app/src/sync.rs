//! Poison-recovering lock helpers for production paths in `fibo-app`.
//!
//! A panic in one background or UI task must not cascade into lock-poison panics
//! across unrelated windows or threads. Every production `Mutex`/`RwLock` lock in
//! `crates/fibo-app/src/` goes through these helpers (matching `ui/theme_cache.rs`
//! and `ui/backdrop.rs`).
use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// Acquires `mutex`, recovering the inner value if a prior holder panicked.
#[inline]
pub fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Acquires `rwlock` for shared reads, recovering the inner value if poisoned.
#[inline]
pub fn read<T: ?Sized>(rwlock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    rwlock.read().unwrap_or_else(|e| e.into_inner())
}

/// Acquires `rwlock` for exclusive writes, recovering the inner value if poisoned.
#[inline]
pub fn write<T: ?Sized>(rwlock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    rwlock.write().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    #[test]
    fn recovers_from_poisoned_mutex_and_rwlock_after_thread_panic() {
        let mutex = Arc::new(Mutex::new(10u32));
        let worker_mutex = Arc::clone(&mutex);
        let joined = std::thread::spawn(move || {
            let mut guard = worker_mutex.lock().unwrap();
            *guard = 42;
            panic!("intentional panic while holding mutex");
        })
        .join();
        assert!(joined.is_err());
        assert!(mutex.is_poisoned());
        assert_eq!(*lock(&mutex), 42);
        *lock(&mutex) = 99;
        assert_eq!(*lock(&mutex), 99);

        let rwlock = Arc::new(RwLock::new(String::from("before")));
        let worker_rw = Arc::clone(&rwlock);
        let joined = std::thread::spawn(move || {
            let mut guard = worker_rw.write().unwrap();
            *guard = String::from("after-panic");
            panic!("intentional panic while holding rwlock write guard");
        })
        .join();
        assert!(joined.is_err());
        assert!(rwlock.is_poisoned());
        assert_eq!(&*read(&rwlock), "after-panic");
        *write(&rwlock) = String::from("recovered");
        assert_eq!(&*read(&rwlock), "recovered");
    }

    fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    fn is_non_production(rel: &str) -> bool {
        rel.ends_with("_tests.rs")
            || rel.ends_with("/tests.rs")
            || rel == "tests.rs"
            || rel.contains("_evidence")
            || rel == "harness.rs"
            || rel.starts_with("harness/")
            || rel.ends_with("_visual.rs")
            || rel.contains("/visual")
            || rel.starts_with("visual")
    }

    /// Strips any inline `#[cfg(test)] mod ... {` section at the tail of a file while
    /// keeping product code that follows out-of-line `#[cfg(test)] mod foo;` declarations.
    fn strip_inline_test_mod(text: &str) -> &str {
        let mut from = 0;
        while let Some(i) = text[from..].find("#[cfg(") {
            let at = from + i;
            let Some(close) = text[at..].find(']') else {
                break;
            };
            let attr = &text[at + 6..at + close];
            let is_test_cfg = attr == "test"
                || attr
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .any(|tok| tok == "test");
            if is_test_cfg {
                let mut rest = text[at + close + 1..].trim_start();
                if let Some(after_pub) = rest.strip_prefix("pub") {
                    rest = after_pub.trim_start();
                    if rest.starts_with('(')
                        && let Some(end) = rest.find(')')
                    {
                        rest = rest[end + 1..].trim_start();
                    }
                }
                let inline = rest
                    .strip_prefix("mod ")
                    .and_then(|r| r.find(['{', ';']).map(|j| r.as_bytes()[j] == b'{'))
                    .unwrap_or(false);
                if inline {
                    return &text[..at];
                }
            }
            from = at + close + 1;
        }
        text
    }

    /// Strips line comments (`//`), block comments (`/* ... */`), and string literals so
    /// documentation or test strings never trigger false positives, while preserving line breaks.
    fn strip_comments_and_strings(src: &str) -> String {
        let b = src.as_bytes();
        let mut out = String::with_capacity(src.len());
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'/' {
                i += 2;
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
                i += 2;
                let mut depth = 1usize;
                while i < b.len() && depth > 0 {
                    if b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
                        depth += 1;
                        i += 2;
                    } else if b[i] == b'*' && i + 1 < b.len() && b[i + 1] == b'/' {
                        depth -= 1;
                        i += 2;
                    } else {
                        if b[i] == b'\n' {
                            out.push('\n');
                        }
                        i += 1;
                    }
                }
                continue;
            }
            if b[i] == b'r' {
                let mut j = i + 1;
                let mut hashes = 0usize;
                while j < b.len() && b[j] == b'#' {
                    hashes += 1;
                    j += 1;
                }
                if j < b.len() && b[j] == b'"' {
                    out.push(' ');
                    i = j + 1;
                    while i < b.len() {
                        if b[i] == b'"'
                            && i + hashes < b.len()
                            && b[i + 1..=i + hashes].iter().all(|&c| c == b'#')
                        {
                            i += 1 + hashes;
                            break;
                        }
                        if b[i] == b'\n' {
                            out.push('\n');
                        }
                        i += 1;
                    }
                    continue;
                }
            }
            if b[i] == b'\'' {
                // Character literal like `'"'` or `'\''` (lifetimes like `'a` have no closing `'`).
                if i + 2 < b.len() && b[i + 1] != b'\\' && b[i + 2] == b'\'' {
                    out.push(' ');
                    i += 3;
                    continue;
                }
                if i + 3 < b.len() && b[i + 1] == b'\\' && b[i + 3] == b'\'' {
                    out.push(' ');
                    i += 4;
                    continue;
                }
            }
            if b[i] == b'"' {
                out.push(' ');
                i += 1;
                while i < b.len() {
                    if b[i] == b'\\' && i + 1 < b.len() {
                        if b[i + 1] == b'\n' {
                            out.push('\n');
                        }
                        i += 2;
                        continue;
                    }
                    if b[i] == b'"' {
                        i += 1;
                        break;
                    }
                    if b[i] == b'\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
                continue;
            }
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
        out
    }

    /// Finds 1-based line numbers of `.(lock|read|write)().(unwrap|expect)(` across whitespace.
    fn find_panicking_lock_calls(code: &str) -> Vec<usize> {
        let cleaned = strip_comments_and_strings(code);
        let bytes = cleaned.as_bytes();
        let mut hits = Vec::new();
        let mut i = 0;
        let mut line = 1usize;
        while i < bytes.len() {
            if bytes[i] == b'\n' {
                line += 1;
                i += 1;
                continue;
            }
            if bytes[i] == b'.' {
                let rest = &cleaned[i + 1..];
                let method = ["lock", "read", "write"]
                    .iter()
                    .find(|m| rest.starts_with(**m));
                if let Some(m) = method {
                    let after_name = rest[m.len()..].trim_start();
                    if let Some(after_open) = after_name.strip_prefix('(')
                        && let Some(after_close) = after_open.trim_start().strip_prefix(')')
                        && let Some(after_dot) = after_close.trim_start().strip_prefix('.')
                    {
                        let panic_fn = ["unwrap", "expect"]
                            .iter()
                            .find(|f| after_dot.starts_with(**f));
                        if let Some(f) = panic_fn
                            && after_dot[f.len()..].trim_start().starts_with('(')
                        {
                            hits.push(line);
                        }
                    }
                }
            }
            i += 1;
        }
        hits
    }

    #[test]
    fn scanner_catches_single_and_multiline_lock_unwraps_and_skips_comments() {
        let sample = r#"
// ignored: m.lock().unwrap()
/* also ignored: rw.read().expect("x") */
let s = "rw.write().unwrap()";
let quote = b'"';
fn bad(m: &Mutex<u8>, rw: &RwLock<u8>) {
    let _ = m.lock().unwrap();
    let _ = m
        .lock()
        .expect("poisoned");
    let _ = rw.read().unwrap();
    let _ = rw
        .write()
        .unwrap();
}
#[cfg(test)]
mod inline_tests {
    fn allowed() { let _ = m.lock().unwrap(); }
}
"#;
        let prod = strip_inline_test_mod(sample);
        assert_eq!(find_panicking_lock_calls(prod), vec![7, 9, 11, 13]);
    }

    #[test]
    fn no_panicking_lock_unwrap_in_production_code() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs(&src, &mut files);
        files.sort();
        let mut violations = Vec::new();
        for path in files {
            let rel = path
                .strip_prefix(&src)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if is_non_production(&rel) {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let prod = strip_inline_test_mod(&text);
            for line in find_panicking_lock_calls(prod) {
                violations.push(format!("crates/fibo-app/src/{rel}:{line}"));
            }
        }
        assert!(
            violations.is_empty(),
            "production code in fibo-app must use crate::sync::{{lock, read, write}} instead of \
             .(lock|read|write)().(unwrap|expect)(...):\n{}",
            violations.join("\n")
        );
    }
}
