//! An idle Claude Code conversation redraws the limits it last heard. A manual reset
//! can lower usage without moving the next reset. Order reports by the conversation's
//! request time, kept separately because a payload may omit either window.
//! The status line supplies no account identity.
use serde_json::{Map, Value};

pub(super) const WINDOWS: [&str; 2] = ["five_hour", "seven_day"];
const ESTIMATE: &str = "fibo_estimated_at";
const REQUEST: &str = "fibo_request_ms";

pub(super) fn merge(
    old: Option<&Value>,
    new: &Value,
    before: Option<u64>,
    asked: Option<u64>,
    request_ms: Option<u64>,
) -> Value {
    let mut out: Map<String, Value> = new.as_object().cloned().unwrap_or_default();
    for key in WINDOWS {
        if let Some(window) = old.and_then(|o| o.get(key)).filter(|w| {
            out.get(key)
                .is_none_or(|came| keep(w, came, before, asked, request_ms))
        }) {
            out.insert(key.to_owned(), window.clone());
            continue;
        }
        if let Some(Value::Object(window)) = out.get_mut(key) {
            if let Some(ms) = request_ms {
                window.insert(REQUEST.into(), ms.into());
            } else if let Some(at) = asked {
                window.insert(ESTIMATE.into(), at.into());
            }
        }
    }
    Value::Object(out)
}

fn keep(
    kept: &Value,
    came: &Value,
    before: Option<u64>,
    asked: Option<u64>,
    request_ms: Option<u64>,
) -> bool {
    let reset = |w: &Value| w["resets_at"].as_f64();
    let used = |w: &Value| w["used_percentage"].as_f64().unwrap_or(0.0);
    match (reset(kept), reset(came)) {
        (Some(k), Some(c)) if k != c => return k > c,
        (Some(_), None) => return true,
        (None, _) => return false,
        _ => {}
    }
    // Partial replies, cache refreshes and truncated logs cannot displace a
    // matched request. A different reset still starts a fresh window above.
    if let Some(last) = kept[REQUEST].as_u64() {
        return request_ms.is_none_or(|ms| last >= ms);
    }
    let estimate = kept[ESTIMATE].as_u64();
    if let Some(ms) = request_ms {
        // On first use an idle conversation may be the first one to redraw.
        // The old snapshot only has whole seconds; the cache clock rounds up.
        return estimate
            .or(before)
            .is_some_and(|last| last > ms.div_ceil(1000));
    }
    match (estimate, asked) {
        (Some(last), Some(at)) => last >= at,
        (Some(_), None) => true,
        // The old maximum may already carry this request's snapshot time.
        // Let the same request supply its actual value once.
        (None, Some(at)) => before.is_some_and(|last| last > at),
        (None, None) => used(kept) > used(came),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Payloads without prompt-cache times still exercise the undated case.
    fn undated(old: Option<&Value>, new: &Value) -> Value {
        merge(old, new, None, None, None)
    }

    fn limits(five: (u64, u64), week: (u64, u64)) -> Value {
        json!({
            "five_hour": { "used_percentage": five.0, "resets_at": five.1 },
            "seven_day": { "used_percentage": week.0, "resets_at": week.1 },
        })
    }
    fn used(v: &Value) -> (u64, u64) {
        let u = |k: &str| v[k]["used_percentage"].as_u64().unwrap();
        (u("five_hour"), u("seven_day"))
    }

    #[test]
    fn a_week_only_report_does_not_advance_the_five_hour_clock() {
        let first = merge(None, &limits((70, 1000), (96, 9000)), None, Some(100), None);
        let week = json!({"seven_day": {"used_percentage": 74, "resets_at": 9000}});
        let current = merge(Some(&first), &week, Some(100), Some(300), None);
        let delayed = limits((2, 1000), (96, 9000));
        let after = merge(Some(&current), &delayed, Some(300), Some(200), None);
        assert_eq!(used(&after), (2, 74));
        // A redraw with neither request time nor a new window cannot undo either drop.
        assert_eq!(merge(Some(&after), &first, Some(300), None, None), after);
    }

    /// 19 → 10 → 19 as seen on 11-16: an idle conversation's old 10 no longer shows.
    #[test]
    fn an_older_conversations_lower_reading_in_the_same_window_does_not_come_back() {
        let kept = limits((19, 1000), (99, 9000));
        let came = limits((10, 1000), (28, 9000));
        assert_eq!(used(&undated(Some(&kept), &came)), (19, 99));
        let more = limits((22, 1000), (99, 9000));
        assert_eq!(used(&undated(Some(&kept), &more)), (22, 99));
    }

    /// A new five hours starts low; an old conversation still in the last one does not undo it.
    #[test]
    fn a_new_window_replaces_the_old_and_the_old_one_cannot_return() {
        let kept = limits((90, 1000), (50, 9000));
        let fresh = limits((2, 19_000), (51, 9000));
        let now = undated(Some(&kept), &fresh);
        assert_eq!(used(&now), (2, 51));
        assert_eq!(used(&undated(Some(&now), &kept)), (2, 51));
    }

    #[test]
    fn a_window_only_one_side_has_is_kept_and_nothing_old_starts_fresh() {
        let kept = limits((19, 1000), (99, 9000));
        let week_only = json!({ "seven_day": { "used_percentage": 99, "resets_at": 9000 } });
        assert_eq!(used(&undated(Some(&kept), &week_only)), (19, 99));
        assert_eq!(used(&undated(None, &kept)), (19, 99));
    }
}
