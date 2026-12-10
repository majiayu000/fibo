//! The round trip to another machine (`machines::latency`), beside its name: what typing
//! there waits for. Under 100 ms reads as here; past 300 ms it is felt on every key.
//! It says which way it is (`ssh 17 ms`, `中继 139 ms`), and its tip how the other way
//! stands (docs/multi-machine/routes.md); 设置 › 其他电脑 writes both ways side by side.
use super::*;
use std::time::Duration;

/// `ssh 23 ms`: the way taken to `host` now and its round trip, while it answers pings.
pub(super) fn round_trip_words(host: &str) -> Option<String> {
    let rtt = crate::machines::latency(host)?;
    let ms = ms_words(rtt);
    Some(match crate::attach::route(host) {
        Some(route) => format!("{} {ms}", route.via.word()),
        None => ms,
    })
}

/// How the way not taken stands: `中继 139 ms`, `中继：没配对`; None with only one way.
pub(super) fn other_way(host: &str) -> Option<String> {
    let (via, state) = crate::attach::route(host)?.other?;
    Some(match state {
        Ok(rtt) => t!(
            "另一条：{way} {ms} ms",
            way = via.word(),
            ms = rtt.as_millis().to_string()
        ),
        Err(why) => t!("另一条：{way}：{why}", way = via.word(), why),
    })
}

/// [`round_trip_words`] in the color of how it feels, the other way in its tip.
pub(super) fn latency_tag(host: &str) -> Option<gpui::Stateful<gpui::Div>> {
    let words = round_trip_words(host)?;
    let tone = feel(crate::machines::latency(host)?);
    let tag = div()
        .id(gpui::ElementId::Name(format!("latency-{host}").into()))
        .flex_shrink_0()
        .text_color(tone.ink())
        .child(words);
    Some(match other_way(host) {
        Some(other) => tag.tooltip(super::diagnostics::tip(vec![other])),
        None => tag,
    })
}

fn ms_words(rtt: Duration) -> String {
    match rtt.as_millis() {
        0 => t!("<1 ms").to_owned(),
        ms => t!("{ms} ms", ms = ms.to_string()),
    }
}
/// How a round trip feels: under 100 ms as here, past 300 ms on every key.
fn feel(rtt: Duration) -> Tone {
    match rtt.as_millis() {
        0..100 => Tone::Ok,
        100..300 => Tone::Warn,
        _ => Tone::Danger,
    }
}

/// 设置 › 其他电脑: the way taken and its round trip, then the other way beside it rather
/// than in a tip, since this is where the way is chosen. The tone is the taken way's, as
/// beside the name in the sidebar; None while the machine is not reached.
pub(super) fn both_ways(spec: &crate::machines::Spec) -> (Option<Tone>, String) {
    ways_words(
        crate::machines::latency(&spec.host),
        crate::attach::route(&spec.host),
        crate::machines::relay_paired(&spec.host),
        spec,
    )
}

fn ways_words(
    rtt: Option<Duration>,
    route: Option<crate::attach::Route>,
    relay_paired: bool,
    spec: &crate::machines::Spec,
) -> (Option<Tone>, String) {
    use crate::machines::Via;
    let Some(rtt) = rtt else {
        return (None, t!("还没连上").to_owned());
    };
    let via = route.as_ref().map_or(spec.via, |r| r.via);
    let other = match route.and_then(|r| r.other) {
        Some((way, Ok(other))) => Some(format!("{} {}", way.word(), ms_words(other))),
        Some((way, Err(why))) => Some(t!("{way}：{why}", way = way.word(), why)),
        None if !relay_paired => (via == Via::Ssh).then(|| t!("没配中继").to_owned()),
        None => Some(t!("{way}（没在用）", way = via.other().word())),
    };
    let taken = format!("{} {}", via.word(), ms_words(rtt));
    let words = match other {
        Some(other) => t!("{taken}（正在走） · {other}", taken, other),
        None => taken,
    };
    (Some(feel(rtt)), words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attach::Route;
    use crate::machines::{Spec, Via};

    fn ms(n: u64) -> Option<Duration> {
        Some(Duration::from_millis(n))
    }
    fn auto() -> Spec {
        let mut spec = Spec::new("agentos".into());
        spec.auto = true;
        spec
    }

    #[test]
    fn both_ways_side_by_side_the_taken_first() {
        let route = Route {
            via: Via::Relay,
            other: Some((Via::Ssh, Ok(Duration::from_millis(593)))),
        };
        let (tone, words) = ways_words(ms(207), Some(route), true, &auto());
        assert_eq!(words, "中继 207 ms（正在走） · ssh 593 ms");
        assert!(tone == Some(Tone::Warn));
    }

    #[test]
    fn a_way_down_says_why_and_one_not_used_says_so() {
        let down = Route {
            via: Via::Ssh,
            other: Some((Via::Relay, Err("连不上".into()))),
        };
        assert_eq!(
            ways_words(ms(20), Some(down), true, &auto()).1,
            "ssh 20 ms（正在走） · 中继：连不上"
        );
        let only_ssh = Route {
            via: Via::Ssh,
            other: None,
        };
        let spec = Spec::new("agentos".into());
        assert_eq!(
            ways_words(ms(20), Some(only_ssh), true, &spec).1,
            "ssh 20 ms（正在走） · 中继（没在用）"
        );
    }

    #[test]
    fn ssh_alone_says_the_relay_is_not_paired_and_unreached_has_no_tone() {
        let spec = Spec::new("mini".into());
        let route = Route {
            via: Via::Ssh,
            other: None,
        };
        let (tone, words) = ways_words(ms(23), Some(route), false, &spec);
        assert_eq!(words, "ssh 23 ms（正在走） · 没配中继");
        assert!(tone == Some(Tone::Ok));
        assert!(ways_words(None, None, false, &spec).0.is_none());
    }
}
