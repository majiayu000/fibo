use fibo_core::git_head::Divergence;

/// `↑2 ↓1`, leaving out a side that is zero; nothing when even.
pub(super) fn divergence_label((ahead, behind): Divergence) -> Option<String> {
    let parts: Vec<String> = [(ahead, '↑'), (behind, '↓')]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, arrow)| format!("{arrow}{n}"))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn label_leaves_out_zero_sides() {
        assert_eq!(divergence_label((0, 0)), None);
        assert_eq!(divergence_label((2, 0)).as_deref(), Some("↑2"));
        assert_eq!(divergence_label((2, 1)).as_deref(), Some("↑2 ↓1"));
    }
}
