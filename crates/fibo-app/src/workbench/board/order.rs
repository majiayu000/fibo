//! The order of a column's cards, this machine's and others' together.
use super::*;
use fibo_remote::protocol::Card;

/// Tie-break on the conversation, never its terminal or the route used to open it.
/// The last field carries the board id and workspace hint through the sort.
pub(super) fn order_indexed<T>(column: Column, keyed: &mut [(usize, u64, &str, T)]) {
    match column {
        Column::Needs => keyed.sort_by_key(|&(tier, at, session, _)| (tier, at, session)),
        _ => keyed.sort_by_key(|&(_, at, session, _)| (std::cmp::Reverse(at), session)),
    }
}

pub(super) fn terminal_order(card: &Card, column: Column) -> (usize, u64, &str) {
    let at = if column == Column::Running {
        card.running_since
    } else {
        card.updated
    };
    (
        card_tier(card),
        at.unwrap_or(0),
        card.session.as_deref().unwrap_or(&card.id),
    )
}

/// Where another machine's terminal stands in 要你处理. An older host may name no state
/// for one that asks before any conversation.
pub(super) fn card_tier(card: &Card) -> usize {
    let asks = card.approval.is_some() || card.waiting.is_some();
    (card.status.as_deref().and_then(Status::from_key))
        .or(asks.then_some(Status::Waiting))
        .map_or(usize::MAX, needs_order)
}
