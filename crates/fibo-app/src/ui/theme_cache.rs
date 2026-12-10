//! Active theme palette storage and precomputed status/tone color tables.
//!
//! Swapping themes or dragging RGB sliders overwrites a single `Arc<Installed>` slot
//! instead of leaking each intermediate `Palette` on the heap. Hot-path token readers
//! consult a generation-checked thread-local copy so rendering neither locks nor bumps
//! reference counts on every color read.
use super::{Palette, Scheme, Status, hsla, legible, tone_of_uncached};
use gpui::{App, Font, FontFallbacks, FontFeatures, Hsla, SharedString, font};
use std::borrow::Borrow;
use std::cell::RefCell;
use std::ops::Deref;
use std::sync::{
    Arc, LazyLock, OnceLock, RwLock,
    atomic::{AtomicU64, Ordering},
};

const DEFAULT_YELLOW: u32 = 0xe5b83b;
const DEFAULT_GREEN: u32 = 0x3fb27f;
const DEFAULT_SLATE: u32 = 0x8a9bb0;
const DEFAULT_ORANGE: u32 = 0xe8732c;
const DEFAULT_RED: u32 = 0xe5534b;

const fn default_status_hue(status: Status) -> Option<u32> {
    match status {
        Status::Waiting => Some(DEFAULT_ORANGE),
        Status::Error => Some(DEFAULT_RED),
        Status::Running => Some(DEFAULT_YELLOW),
        Status::Review | Status::Background => Some(DEFAULT_GREEN),
        Status::Paused | Status::Fresh | Status::Deferred => Some(DEFAULT_SLATE),
        Status::Stale | Status::Closed => None,
    }
}

fn status_index(status: Status) -> usize {
    Status::ALL
        .iter()
        .position(|s| *s == status)
        .expect("ALL lists every status")
}

fn status_hue_in(status: Status, p: &Palette) -> u32 {
    p.status[status_index(status)]
        .or(default_status_hue(status))
        .unwrap_or(p.muted)
}

fn tone_hue_in(index: usize, p: &Palette) -> u32 {
    p.tones[index].unwrap_or([DEFAULT_GREEN, DEFAULT_ORANGE, DEFAULT_RED][index])
}

struct Installed {
    palette: Palette,
    status: [(Hsla, Hsla, Hsla); Status::ALL.len()],
    tones: [(u32, (u32, u32, u32)); 3],
}

impl Installed {
    fn new(palette: Palette) -> Self {
        let mut status = [(Hsla::default(), Hsla::default(), Hsla::default()); Status::ALL.len()];
        for (i, &group) in Status::ALL.iter().enumerate() {
            let hue = status_hue_in(group, &palette);
            let (dot, ink, bg) = match group {
                Status::Stale => (legible(hue, &palette), palette.secondary, palette.raised),
                _ => tone_of_uncached(hue, &palette),
            };
            status[i] = (hsla(dot), hsla(ink), hsla(bg));
        }
        let mut tones = [(0u32, (0u32, 0u32, 0u32)); 3];
        for (i, slot) in tones.iter_mut().enumerate() {
            let hue = tone_hue_in(i, &palette);
            *slot = (hue, tone_of_uncached(hue, &palette));
        }
        Self {
            palette,
            status,
            tones,
        }
    }

    fn cached_tone_of(&self, hue: u32, p: &Palette) -> Option<(u32, u32, u32)> {
        if self.palette.terminal_bg != p.terminal_bg
            || self.palette.vivid != p.vivid
            || self.palette.ink_share != p.ink_share
            || self.palette.wash_share != p.wash_share
        {
            return None;
        }
        self.tones
            .iter()
            .find_map(|&(h, colors)| (h == hue).then_some(colors))
    }
}

struct ThemeSlot {
    version: AtomicU64,
    current: RwLock<Arc<Installed>>,
}

impl ThemeSlot {
    fn new(palette: Palette) -> Self {
        Self {
            version: AtomicU64::new(1),
            current: RwLock::new(Arc::new(Installed::new(palette))),
        }
    }

    fn load(&self) -> (u64, Arc<Installed>) {
        let ver = self.version.load(Ordering::Acquire);
        let arc = self
            .current
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        (ver, arc)
    }

    fn install(&self, palette: Palette) -> bool {
        {
            let current = self.current.read().unwrap_or_else(|e| e.into_inner());
            if current.palette == palette {
                return false;
            }
        }
        let next = Arc::new(Installed::new(palette));
        let mut guard = self.current.write().unwrap_or_else(|e| e.into_inner());
        if guard.palette == palette {
            return false;
        }
        *guard = next;
        self.version.fetch_add(1, Ordering::Release);
        drop(guard);
        true
    }
}

static GLOBAL: LazyLock<ThemeSlot> =
    LazyLock::new(|| ThemeSlot::new(Palette::of_scheme(Scheme::Dark)));

thread_local! {
    static LOCAL: RefCell<(u64, Arc<Installed>)> = RefCell::new(GLOBAL.load());
}

/// A read handle to the currently installed palette. Cloning or dropping never leaks.
pub struct PaletteRef(Arc<Installed>);

impl Deref for PaletteRef {
    type Target = Palette;
    fn deref(&self) -> &Self::Target {
        &self.0.palette
    }
}

impl Borrow<Palette> for PaletteRef {
    fn borrow(&self) -> &Palette {
        &self.0.palette
    }
}

fn with_installed<R>(f: impl FnOnce(&Installed) -> R) -> R {
    let ver = GLOBAL.version.load(Ordering::Acquire);
    LOCAL.with(|cell| {
        {
            let entry = cell.borrow();
            if entry.0 == ver {
                return f(&entry.1);
            }
        }
        let fresh = GLOBAL.load();
        let mut entry = cell.borrow_mut();
        *entry = fresh;
        f(&entry.1)
    })
}

pub(super) fn with_palette<R>(f: impl FnOnce(&Palette) -> R) -> R {
    with_installed(|inst| f(&inst.palette))
}

pub(super) fn palette() -> PaletteRef {
    let ver = GLOBAL.version.load(Ordering::Acquire);
    let arc = LOCAL.with(|cell| {
        {
            let entry = cell.borrow();
            if entry.0 == ver {
                return entry.1.clone();
            }
        }
        let fresh = GLOBAL.load();
        let arc = fresh.1.clone();
        let mut entry = cell.borrow_mut();
        *entry = fresh;
        arc
    });
    PaletteRef(arc)
}

pub(super) fn status_colors(status: Status) -> (Hsla, Hsla, Hsla) {
    let ix = status_index(status);
    with_installed(|inst| inst.status[ix])
}

pub(super) fn cached_tone_of(hue: u32, p: &Palette) -> Option<(u32, u32, u32)> {
    with_installed(|inst| inst.cached_tone_of(hue, p))
}

pub(super) fn install(palette: Palette) -> bool {
    GLOBAL.install(palette)
}

/// Numbers that change in place keep their width. Shared `Arc` avoids per-call allocation.
pub(super) fn tabular() -> FontFeatures {
    static TABULAR: LazyLock<FontFeatures> =
        LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
    TABULAR.clone()
}

pub(super) fn mono_family(cx: &App) -> SharedString {
    static MONO: OnceLock<SharedString> = OnceLock::new();
    MONO.get_or_init(|| {
        let names = cx.text_system().all_font_names();
        ["JetBrains Mono", "SF Mono", "Menlo"]
            .into_iter()
            .find(|candidate| names.iter().any(|n| n == candidate))
            .unwrap_or("Menlo")
            .into()
    })
    .clone()
}

pub(super) fn mono(cx: &App) -> Font {
    static MONO_FONT: OnceLock<Font> = OnceLock::new();
    MONO_FONT
        .get_or_init(|| {
            let mut face = font(mono_family(cx));
            // Terminal cells are independently addressable; match Ghostty's reference
            // configuration rather than letting contextual ligatures cross cell edits.
            face.features = FontFeatures(Arc::new(vec![("liga".into(), 0), ("calt".into(), 0)]));
            face.fallbacks = Some(FontFallbacks::from_fonts(vec![
                "Symbols Nerd Font Mono".into(),
            ]));
            face
        })
        .clone()
}

/// Uncached status color calculation used by contrast floor tests.
#[cfg(test)]
pub(super) fn status_colors_uncached(status: Status, p: &Palette) -> (u32, u32, u32) {
    let hue = status_hue_in(status, p);
    match status {
        Status::Stale => (legible(hue, p), p.secondary, p.raised),
        _ => tone_of_uncached(hue, p),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::{Theme, contrast};

    #[test]
    fn repeated_palette_installs_release_previous_versions() {
        let base = Palette::of_scheme(Scheme::Dark);
        let slot = ThemeSlot::new(base);
        let mut tracked = Vec::new();
        for step in 1u32..=120 {
            let mut p = base;
            p.accent = step;
            assert!(slot.install(p));
            assert!(
                !slot.install(p),
                "reinstalling identical palette is a no-op"
            );
            tracked.push(Arc::downgrade(&slot.load().1));
        }
        // Restoring the base palette drops every intermediate preview palette cleanly.
        assert!(slot.install(base));
        let leaked = tracked.iter().filter(|w| w.strong_count() > 0).count();
        assert_eq!(leaked, 0, "preview palettes must be freed after switching");
    }

    #[test]
    fn precomputed_status_and_tone_colors_match_uncached_calculation() {
        for scheme in [Scheme::Dark, Scheme::Light, Scheme::Slate] {
            let p = Palette::of_scheme(scheme);
            let inst = Installed::new(p);
            for status in Status::ALL {
                let (dot, ink, bg) = status_colors_uncached(status, &p);
                assert_eq!(
                    inst.status[status_index(status)],
                    (hsla(dot), hsla(ink), hsla(bg))
                );
                if scheme == Scheme::Light {
                    assert!(contrast(dot, p.pane) >= 3.);
                    assert!(contrast(ink, p.pane) >= 4.5);
                }
            }
            for tone in crate::ui::tone::Tone::ALL {
                let hue = tone_hue_in(tone as usize, &p);
                assert_eq!(
                    inst.cached_tone_of(hue, &p),
                    Some(tone_of_uncached(hue, &p))
                );
            }
        }
    }

    #[test]
    fn tabular_features_share_one_allocation() {
        let a = Theme::tabular();
        let b = Theme::tabular();
        assert!(Arc::ptr_eq(&a.0, &b.0));
    }
}
