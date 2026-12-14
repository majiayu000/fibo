//! Lightweight bilingual text helpers backed by `fibo_core_types::lang`.
//!
//! `fibo-remote` sits below `fibo-core` (and builds inside the standalone relay),
//! so it shares process language state through `fibo-core-types::lang` instead of
//! depending on `fibo-core`.

/// Bilingual `&'static str`: checked by `crates/fibo-core/tests/i18n.rs`.
macro_rules! bi {
    ($zh:literal, $en:literal) => {
        fibo_core_types::lang::pick($zh, $en)
    };
}

/// Bilingual formatted `String`: both templates are type-checked by `format!` and
/// checked for matching placeholders & non-CJK English by `crates/fibo-core/tests/i18n.rs`.
macro_rules! bi_fmt {
    ($zh:literal, $en:literal $(, $($arg:tt)*)?) => {
        if fibo_core_types::lang::is_english() {
            format!($en $(, $($arg)*)?)
        } else {
            format!($zh $(, $($arg)*)?)
        }
    };
}
