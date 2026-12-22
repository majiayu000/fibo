//! Reads what `claude -p /usage --output-format json` said. Words meant for a person, not an
//! interface, so whatever it can't tell is an error: that is not knowing, and the last reading
//! stays. "No limits" is only what it says when it prints nothing but the session's cost (an API
//! key, or no sign-in).
use fibo_core::quota_limit::reset_time;
use regex::Regex;
use serde_json::{json, Value};
use std::sync::OnceLock;

const SESSION: i64 = 5 * 3600;
const WEEK: i64 = 7 * 86_400;
/// From here on the account's own window, the next read comes sooner.
const NEAR: f64 = 90.;

macro_rules! pattern {
    ($name:ident, $text:literal) => {
        fn $name() -> &'static Regex {
            static RE: OnceLock<Regex> = OnceLock::new();
            RE.get_or_init(|| Regex::new($text).expect("a valid pattern"))
        }
    };
}
// An HTTP status or a lost sign-in beside the figures: they may be someone else's or old.
pattern!(
    denied,
    r"(?i)\b(401|403)\b|not (logged|signed) in|signed out|sign-in (has )?expired|unauthorized|forbidden|authentication (failed|required)|invalid (access )?token"
);
// "Last 7d · 403 requests · 388 sessions" counts requests: it is no HTTP 403.
pattern!(
    counts,
    r"(?: · )?Last [0-9]+[a-z]+ · [0-9][0-9,]* requests? · [0-9][0-9,]* sessions?"
);
pattern!(
    window,
    r"^Current (session|week(?: \(([^)]+)\))?):\s*([0-9.]+)% used(?:\s*·\s*resets (.+))?$"
);
pattern!(colors, "\u{1b}\\[[0-9;]*m");

/// `{at, session?, week?, models, near}` as `quota.json` points at it; just `{at}` with no limits.
pub(super) fn read(text: &str, now: i64) -> Result<Value, String> {
    let text = colors().replace_all(text, "");
    let text = text.trim();
    // What follows is advice on using less, whose words are nothing to read limits from.
    let head = text.split("What's contributing").next().unwrap_or_default();
    let head = counts().replace_all(head, "");
    let lines: Vec<&str> = (head.lines().map(str::trim))
        .filter(|l| !l.is_empty())
        .collect();
    if let Some(line) = lines.iter().find(|l| denied().is_match(l)) {
        return Err((*line).to_owned());
    }
    let (mut session, mut week, mut models) = (None, None, Vec::<Value>::new());
    for line in &lines {
        let Some(m) = window().captures(line) else {
            continue;
        };
        let Ok(used) = m[3].parse::<f64>() else {
            continue;
        };
        let resets = m.get(4).map_or("", |r| r.as_str());
        if &m[1] == "session" {
            session.get_or_insert(reading(used, resets, now, SESSION));
            continue;
        }
        let scope = m.get(2).map_or("", |s| s.as_str()).trim();
        let scope = strip_only(scope);
        if scope.is_empty() || scope.eq_ignore_ascii_case("all models") {
            week.get_or_insert(reading(used, resets, now, WEEK));
        } else if !models.iter().any(|x| x["name"] == scope) {
            let mut model = reading(used, resets, now, WEEK);
            model["name"] = scope.into();
            models.push(model);
        }
    }
    if session.is_none() && week.is_none() && models.is_empty() {
        if lines.iter().any(|l| l.starts_with("Total cost:")) {
            return Ok(json!({ "at": now }));
        }
        // Still loading, the usage page refusing for a while, a format not seen yet.
        return Err(match lines.as_slice() {
            [] => "/usage 什么也没说".to_owned(),
            said => format!(
                "/usage 没给额度：{}",
                said[..said.len().min(2)]
                    .join(" ")
                    .chars()
                    .take(200)
                    .collect::<String>()
            ),
        });
    }
    // The account's own windows: when these run out it stops, so read sooner.
    let near = [&session, &week]
        .into_iter()
        .flatten()
        .any(|w| w["used"].as_f64().is_some_and(|u| u >= NEAR));
    let mut doc = json!({ "at": now, "models": models, "near": near });
    if let Some(s) = session {
        doc["session"] = s;
    }
    if let Some(w) = week {
        doc["week"] = w;
    }
    Ok(doc)
}

fn strip_only(scope: &str) -> &str {
    let cut = scope.len().saturating_sub(" only".len());
    match scope.get(cut..) {
        Some(end) if end.eq_ignore_ascii_case(" only") => &scope[..cut],
        _ => scope,
    }
}

fn reading(used: f64, resets: &str, now: i64, span: i64) -> Value {
    json!({ "used": used, "resets_at": reset_time(resets, now, span) })
}

#[cfg(test)]
#[path = "usage_text_tests.rs"]
mod tests;
