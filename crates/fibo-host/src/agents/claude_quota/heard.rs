//! When the limits kept in `statusline.json` were heard from the server. Every conversation's
//! status line rewrites the file, an idle one included, so its modification time says only
//! that some window drew a line: Fibo showed a day-old reading as 「刚刚」 and never as old.
//! The time kept beside the limits moves only on news: a conversation that asked the server
//! later than the last news, or limits that changed.
use serde_json::Value;

/// Where it is kept in `statusline.json`, the pointer the plugin's `quota.json` reads.
pub(super) const KEY: &str = "fibo_heard_at";

/// When the conversation behind `doc` last asked the server, Unix seconds: its prompt cache
/// expires `ttl` after its latest request. None when the payload doesn't say (an older
/// Claude Code), or says a time still to come.
pub(super) fn asked_at(doc: &Value, now: u64) -> Option<u64> {
    let cache = &doc["prompt_cache"];
    let expires = cache["expires_at"].as_f64().filter(|t| *t > 0.)? as u64;
    let at = expires.checked_sub(seconds(cache["ttl"].as_str()?)?)?;
    (at <= now).then_some(at)
}

/// "5m", "1h", "30s" as seconds.
fn seconds(ttl: &str) -> Option<u64> {
    let unit = match ttl.chars().last()? {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        _ => return None,
    };
    ttl[..ttl.len() - 1].parse::<u64>().ok()?.checked_mul(unit)
}

/// The time to keep: `before` (what the file said, or when it was written if it was written
/// before this time was kept) moved up to when this conversation asked, or to now when the
/// limits changed and it doesn't say when it asked. Never back: a conversation that asked
/// earlier than the last news adds nothing.
pub(super) fn heard_at(before: Option<u64>, asked: Option<u64>, changed: bool, now: u64) -> u64 {
    let this = asked.or(changed.then_some(now));
    match (before, this) {
        (Some(b), Some(t)) => b.max(t),
        (Some(b), None) => b,
        (None, t) => t.unwrap_or(now),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn payload(expires_at: u64, ttl: &str) -> Value {
        json!({ "prompt_cache": { "expires_at": expires_at, "ttl": ttl } })
    }

    #[test]
    fn the_request_is_the_cache_expiry_less_its_life() {
        assert_eq!(asked_at(&payload(10_000, "1h"), 20_000), Some(6_400));
        assert_eq!(asked_at(&payload(10_000, "5m"), 20_000), Some(9_700));
        // Unknown, missing or from the future: not said.
        assert_eq!(asked_at(&payload(10_000, "1d"), 20_000), None);
        assert_eq!(asked_at(&json!({}), 20_000), None);
        assert_eq!(asked_at(&payload(10_000, "5m"), 9_000), None);
    }

    #[test]
    fn only_news_moves_it() {
        // An idle conversation that asked long ago: the time stays.
        assert_eq!(heard_at(Some(5_000), Some(1_000), false, 9_000), 5_000);
        // One that asked since, with the same numbers: the reading is confirmed then.
        assert_eq!(heard_at(Some(5_000), Some(8_000), false, 9_000), 8_000);
        // An older Claude Code that doesn't say: only a change counts, as now.
        assert_eq!(heard_at(Some(5_000), None, false, 9_000), 5_000);
        assert_eq!(heard_at(Some(5_000), None, true, 9_000), 9_000);
        // Nothing before: when it asked, else now.
        assert_eq!(heard_at(None, Some(1_000), true, 9_000), 1_000);
        assert_eq!(heard_at(None, None, false, 9_000), 9_000);
    }
}
