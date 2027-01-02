//! Shared look and controls: design tokens, the text field and small view pieces.
pub mod app_icon;
pub mod appearance;
pub mod backdrop;
pub mod color_migration;
pub mod field;
pub mod hook_hint;
pub mod icons;
pub mod language;
pub mod markdown;
pub mod palette;
pub mod peek;
pub mod pinned_ask;
pub mod pr_checks;
pub mod running_spin;
pub mod space_themes;
pub mod status_colors;
pub mod style;
pub mod terminal_text;
pub mod theme;
pub mod themes;
pub mod tone;
pub mod verbose_log;
pub mod widgets;
pub mod words;

#[cfg(feature = "visual-test")]
static FORCE_WINDOW_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Whether the window is treated as active for focus/animation gating.
///
/// Outside `visual-test`, this is a direct pass-through to `window.is_window_active()`.
/// Unattended performance probes can hold it active so off-screen/background runs still
/// exercise real cursor-blink and board-motion timers deterministically.
#[inline]
pub fn window_active(window: &gpui::Window) -> bool {
    #[cfg(feature = "visual-test")]
    if FORCE_WINDOW_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
        return true;
    }
    window.is_window_active()
}

#[cfg(feature = "visual-test")]
pub fn visual_hold_window_active(active: bool) -> bool {
    FORCE_WINDOW_ACTIVE.swap(active, std::sync::atomic::Ordering::Relaxed)
}
