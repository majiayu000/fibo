//! The order of a column's cards, this machine's and others' together.
use super::*;
use fibo_remote::protocol::Card;

/// Break equal start times by stable card ID, even if the workspace changes order. The
/// first of each is 要你处理's tier (`needs_order`), as the sidebar and ⌘J have it.
pub(super) fn order_indexed(column: Column, keyed: &mut [(usize, u64, String, Option<usize>)]) {
    match column {
        Column::Needs => keyed.sort_by_key(|(tier, at, ..)| (*tier, *at)),
        Column::Running => keyed.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.cmp(&b.2))),
        _ => keyed.sort_by_key(|(_, at, ..)| std::cmp::Reverse(*at)),
    }
}

/// Where another machine's terminal stands in 要你处理. An older host may name no state
/// for one that asks before any conversation.
pub(super) fn card_tier(card: &Card) -> usize {
    let asks = card.approval.is_some() || card.waiting.is_some();
    (card.status.as_deref().and_then(Status::from_key))
        .or(asks.then_some(Status::Waiting))
        .map_or(usize::MAX, needs_order)
}
