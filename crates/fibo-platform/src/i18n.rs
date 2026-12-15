//! Lightweight bilingual text selection for OS-layer messages.
//!
//! `fibo-platform` sits below `fibo-core`, so it cannot depend on `fibo_core::i18n`.
//! `fibo_core::i18n::set` calls [`set_english`] whenever the app or CLI changes language;
//! standalone callers (tests, tools) fall back to `MOORING_LANG` / `FIBO_LANG`
//! (`en` → English, anything else or unset → Chinese).
use std::sync::atomic::{AtomicU8, Ordering};

const UNSET: u8 = 0;
const ZH: u8 = 1;
const EN: u8 = 2;

static LANG: AtomicU8 = AtomicU8::new(UNSET);

/// Sets the process language explicitly (called by `fibo_core::i18n::set`).
pub fn set_english(english: bool) {
    LANG.store(if english { EN } else { ZH }, Ordering::Relaxed);
}

/// Whether user-facing text should be rendered in English.
pub fn is_english() -> bool {
    match LANG.load(Ordering::Relaxed) {
        EN => true,
        ZH => false,
        _ => env_is_english(),
    }
}

/// Picks `zh` or `en` according to the active language.
pub(crate) fn pick(zh: &'static str, en: &'static str) -> &'static str {
    if is_english() { en } else { zh }
}

fn env_is_english() -> bool {
    parse_env(
        std::env::var("MOORING_LANG").ok().as_deref(),
        std::env::var("FIBO_LANG").ok().as_deref(),
    )
}

fn parse_env(mooring: Option<&str>, fibo: Option<&str>) -> bool {
    [mooring, fibo]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|v| !v.is_empty())
        .is_some_and(|v| v.eq_ignore_ascii_case("en"))
}

/// Bilingual `&'static str`: checked by `crates/fibo-core/tests/i18n.rs`.
macro_rules! bi {
    ($zh:literal, $en:literal) => {
        $crate::i18n::pick($zh, $en)
    };
}

/// Bilingual formatted `String`: both templates are type-checked by `format!` and
/// checked for matching placeholders & non-CJK English by `crates/fibo-core/tests/i18n.rs`.
macro_rules! bi_fmt {
    ($zh:literal, $en:literal $(, $($arg:tt)*)?) => {
        if $crate::i18n::is_english() {
            format!($en $(, $($arg)*)?)
        } else {
            format!($zh $(, $($arg)*)?)
        }
    };
}

/// Bilingual `const` pair `(&'static str, &'static str)` where both halves are exported
/// separately (e.g. `FILE_MANAGER` / `FILE_MANAGER_EN`).
macro_rules! bi_pair {
    ($zh:literal, $en:literal) => {
        ($zh, $en)
    };
}

#[cfg(test)]
mod tests {
    use super::parse_env;

    #[test]
    fn env_language_prefers_mooring_then_fibo_and_defaults_to_chinese() {
        assert!(!parse_env(None, None));
        assert!(!parse_env(Some(""), Some("")));
        assert!(!parse_env(Some("zh"), Some("en")));
        assert!(parse_env(Some("en"), Some("zh")));
        assert!(parse_env(Some(" EN "), None));
        assert!(parse_env(None, Some("en")));
        assert!(parse_env(Some("  "), Some("en")));
        assert!(!parse_env(Some("auto"), None));
    }
}
