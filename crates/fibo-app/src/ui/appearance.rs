//! Which theme shows: light or dark or following macOS, and one theme for each side.
//! The selected mode and both theme IDs are saved in a single `appearance.json`.
use super::{
    palette::Palette,
    style::Style,
    theme::Theme,
    themes::{Entry, Themes},
};
use fibo_core::theme::ThemeFile;
use fibo_core::{scheme::LaunchColors, terminal::Scheme};
use gpui::{App, Global, WindowAppearance};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Follows macOS, switching when the system does.
    System,
    Light,
    /// Until one is picked: the dark workbench of docs/sidebar-redesign/flat.html.
    #[default]
    Dark,
}
impl Mode {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];
    pub fn label(self) -> &'static str {
        match self {
            Self::System => t!("跟随系统"),
            Self::Light => t!("亮色"),
            Self::Dark => t!("暗色"),
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Appearance {
    pub mode: Mode,
    pub light: String,
    pub dark: String,
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            light: Scheme::Light.name().to_owned(),
            dark: Scheme::Dark.name().to_owned(),
        }
    }
}
impl Global for Appearance {}
impl Appearance {
    /// What `appearance` held: the mode, or from before themes a dark scheme's name.
    fn with_saved_mode(mut self, text: &str) -> Self {
        let text = text.trim();
        if let Some(mode) = Mode::ALL.into_iter().find(|m| m.name() == text) {
            self.mode = mode;
        } else if let Some(scheme) = Scheme::ALL.into_iter().find(|s| s.name() == text) {
            self.mode = Mode::Dark;
            self.dark = scheme.name().to_owned();
        }
        self
    }
    pub fn load() -> Self {
        super::status_colors::config_dir().map_or_else(Self::default, |dir| Self::load_at(&dir))
    }

    fn load_at(dir: &Path) -> Self {
        if let Ok(bytes) = std::fs::read(dir.join("appearance.json"))
            && let Ok(saved) = serde_json::from_slice(&bytes)
        {
            return saved;
        }
        let read = |name: &str| {
            let text = std::fs::read_to_string(dir.join(name)).ok()?;
            Some(text.trim().to_owned()).filter(|t| !t.is_empty())
        };
        let mut out = read("appearance")
            .map_or_else(Self::default, |text| Self::default().with_saved_mode(&text));
        if let Some(id) = read("theme-light") {
            out.light = id;
        }
        if let Some(id) = read("theme-dark") {
            out.dark = id;
        }
        out
    }

    pub(super) fn save(&self) -> Result<(), String> {
        let dir = super::status_colors::config_dir().ok_or(t!("找不到配置目录"))?;
        self.save_at(&dir)
    }

    fn save_at(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir)
            .map_err(|e| t!("无法保存 {path}：{e}", path = dir.display(), e))?;
        let file = dir.join("appearance.json");
        let value = serde_json::to_vec(self)
            .map_err(|e| t!("无法保存 {path}：{e}", path = file.display(), e))?;
        fibo_platform::fs::write_atomic(&file, &value)
            .map_err(|e| t!("无法保存 {path}：{e}", path = file.display(), e))
    }
    /// Which side shows. The terminal-native style is dark unless light was picked
    /// outright (Keepline repo, specs/terminal-workbench/design/main-directions.html).
    pub fn shows_light(&self, system: WindowAppearance, style: Style) -> bool {
        match (self.mode, system) {
            (Mode::Light, _) => true,
            (Mode::Dark, _) => false,
            (Mode::System, _) if style == Style::Terminal => false,
            (Mode::System, WindowAppearance::Light | WindowAppearance::VibrantLight) => true,
            (Mode::System, WindowAppearance::Dark | WindowAppearance::VibrantDark) => false,
        }
    }
    /// The theme a side uses; one that is gone, or now on the other side, gives way to
    /// that side's default.
    pub fn entry<'a>(&self, themes: &'a Themes, light: bool) -> Option<&'a Entry> {
        let id = if light { &self.light } else { &self.dark };
        themes
            .get(id)
            .filter(|entry| entry.light() == light)
            .or_else(|| {
                let fallback = if light { Scheme::Light } else { Scheme::Dark };
                themes.get(fallback.name())
            })
    }
}
/// A draft being edited: shown everywhere, saved nowhere, until 主题编辑器 says.
struct Preview(Option<Palette>);
impl Global for Preview {}
/// Why the window shows what it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Draft,
    /// The current space has its own theme, so what 外观 chooses shows in other spaces.
    Space,
    Chosen,
}
#[derive(Clone, Copy, Debug)]
pub struct Shown<'a> {
    pub source: Source,
    pub palette: Palette,
    /// The saved theme behind it; a draft has none.
    pub entry: Option<&'a Entry>,
}
/// The one place that decides what shows: a draft, then the space's theme, then 外观.
pub fn resolve<'a>(
    draft: Option<Palette>,
    space: Option<&'a Entry>,
    chosen: Option<&'a Entry>,
) -> Option<Shown<'a>> {
    match (draft, space, chosen) {
        (Some(palette), ..) => Some(Shown {
            source: Source::Draft,
            palette,
            entry: None,
        }),
        (None, Some(entry), _) => Some(Shown {
            source: Source::Space,
            palette: entry.palette,
            entry: Some(entry),
        }),
        (None, None, Some(entry)) => Some(Shown {
            source: Source::Chosen,
            palette: entry.palette,
            entry: Some(entry),
        }),
        (None, None, None) => None,
    }
}
/// What the window should show now.
pub fn shown(cx: &App) -> Option<Shown<'_>> {
    let draft = cx.try_global::<Preview>().and_then(|p| p.0);
    resolve(draft, super::space_themes::entry(cx), chosen(cx))
}

fn chosen(cx: &App) -> Option<&Entry> {
    let chosen = cx.try_global::<Appearance>()?;
    let light = chosen.shows_light(cx.window_appearance(), super::style::current(cx));
    chosen.entry(cx.try_global::<Themes>()?, light)
}

struct LaunchColorState {
    runtime: PathBuf,
    saved: Option<LaunchColors>,
}
impl Global for LaunchColorState {}

pub fn share_launch_colors(runtime: &Path, cx: &mut App) {
    cx.set_global(LaunchColorState {
        runtime: runtime.to_owned(),
        saved: None,
    });
}

fn save_launch_colors(cx: &mut App) {
    let Some(state) = cx.try_global::<LaunchColorState>() else {
        return;
    };
    let (Some(default), Some(themes)) = (chosen(cx), cx.try_global::<Themes>()) else {
        return;
    };
    let spaces = cx
        .try_global::<super::space_themes::SpaceThemes>()
        .into_iter()
        .flat_map(|spaces| spaces.overrides())
        .filter_map(|(space, theme)| Some((space.clone(), themes.get(theme)?.palette.term)))
        .collect();
    let colors = LaunchColors {
        default: default.palette.term,
        spaces,
    };
    if state.saved.as_ref() == Some(&colors) {
        return;
    }
    match colors.save(&state.runtime) {
        Ok(()) => cx.global_mut::<LaunchColorState>().saved = Some(colors),
        Err(error) => eprintln!("fibo: saving terminal launch colors: {error}"),
    }
}
pub fn preview(file: Option<&ThemeFile>, cx: &mut App) {
    cx.set_global(Preview(file.map(Palette::of_file)));
    if !apply_changed(cx) {
        cx.refresh_windows();
    }
}
/// Re-read the choice against the system appearance and repaint every window.
pub fn apply(cx: &mut App) {
    apply_changed(cx);
}
/// Re-read the choice against the system appearance; returns true when a palette change
/// already triggered `cx.refresh_windows()`.
pub(super) fn apply_changed(cx: &mut App) -> bool {
    save_launch_colors(cx);
    let wanted = shown(cx).map(|shown| shown.palette);
    if let Some(palette) = wanted
        && Theme::install(palette)
    {
        super::backdrop::sync(cx);
        cx.refresh_windows();
        return true;
    }
    false
}
pub fn choose(appearance: Appearance, cx: &mut App) -> Result<(), String> {
    appearance.save()?;
    cx.set_global(appearance);
    if !apply_changed(cx) {
        cx.refresh_windows();
    }
    Ok(())
}
pub fn set_mode(mode: Mode, cx: &mut App) -> Result<(), String> {
    let mut next = cx.try_global::<Appearance>().cloned().unwrap_or_default();
    next.mode = mode;
    choose(next, cx)
}
/// Use a theme on its side, leaving the mode alone: under 跟随系统 the other side only
/// remembers it. `force` also switches to that side.
pub fn set_theme(id: &str, light: bool, force: bool, cx: &mut App) -> Result<(), String> {
    let mut next = cx.try_global::<Appearance>().cloned().unwrap_or_default();
    if light {
        next.light = id.to_owned();
    } else {
        next.dark = id.to_owned();
    }
    if force && next.mode != Mode::System {
        next.mode = if light { Mode::Light } else { Mode::Dark };
    }
    choose(next, cx)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_mode(mode: Mode) -> Appearance {
        Appearance {
            mode,
            ..Appearance::default()
        }
    }
    #[test]
    fn a_draft_beats_a_space_and_a_space_beats_what_is_chosen() {
        let themes = Themes::read(None);
        let (space, chosen) = (themes.get("slate"), themes.get("pine"));
        let draft = Palette::of_scheme(Scheme::Warm);
        let all = resolve(Some(draft), space, chosen).unwrap();
        assert_eq!((all.source, all.palette), (Source::Draft, draft));
        assert!(all.entry.is_none());
        let on_space = resolve(None, space, chosen).unwrap();
        assert_eq!(on_space.source, Source::Space);
        assert_eq!(on_space.entry.unwrap().id, "slate");
        // A space whose theme is gone arrives here as no entry, and 外观 shows.
        let plain = resolve(None, None, chosen).unwrap();
        assert_eq!(plain.source, Source::Chosen);
        assert_eq!(plain.entry.unwrap().id, "pine");
        assert!(resolve(None, None, None).is_none());
    }
    #[test]
    fn every_older_choice_keeps_its_colors() {
        for (text, mode, dark) in [
            ("system", Mode::System, "dark"),
            ("light", Mode::Light, "dark"),
            ("dark", Mode::Dark, "dark"),
            ("slate", Mode::Dark, "slate"),
            ("graphite", Mode::Dark, "graphite"),
            ("warm", Mode::Dark, "warm"),
            ("pine", Mode::Dark, "pine"),
            ("plum\n", Mode::Dark, "plum"),
            ("sepia", Mode::Dark, "dark"),
        ] {
            let a = Appearance::default().with_saved_mode(text);
            assert_eq!((a.mode, a.dark.as_str()), (mode, dark), "{text}");
            assert_eq!(a.light, "light");
        }
    }
    #[test]
    fn a_failed_save_leaves_the_loaded_appearance_and_a_success_installs_all_fields() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("fibo-appearance-{}", std::process::id()));
        fs::create_dir_all(root.join("appearance.json")).unwrap();
        fs::write(root.join("appearance"), "dark").unwrap();
        fs::write(root.join("theme-light"), "light").unwrap();
        fs::write(root.join("theme-dark"), "pine").unwrap();
        let before = Appearance::load_at(&root);
        assert_eq!(before.mode, Mode::Dark);
        assert_eq!(before.dark, "pine");
        let next = Appearance {
            mode: Mode::Light,
            light: "paper".into(),
            ..before.clone()
        };

        assert!(next.save_at(&root).is_err());
        assert_eq!(Appearance::load_at(&root), before);
        fs::remove_dir(root.join("appearance.json")).unwrap();
        next.save_at(&root).unwrap();
        assert_eq!(Appearance::load_at(&root), next);
        assert_eq!(fs::read_to_string(root.join("appearance")).unwrap(), "dark");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn system_follows_macos() {
        let standard = Style::Standard;
        let system = with_mode(Mode::System);
        assert!(system.shows_light(WindowAppearance::VibrantLight, standard));
        assert!(!system.shows_light(WindowAppearance::Dark, standard));
        assert!(!with_mode(Mode::Dark).shows_light(WindowAppearance::Light, standard));
    }
    #[test]
    fn terminal_style_is_dark_unless_light_was_picked() {
        let terminal = Style::Terminal;
        assert!(!with_mode(Mode::System).shows_light(WindowAppearance::Light, terminal));
        assert!(with_mode(Mode::Light).shows_light(WindowAppearance::Dark, terminal));
    }
    #[test]
    fn a_theme_that_is_gone_gives_way_to_its_sides_default() {
        let themes = Themes::read(None);
        let a = Appearance {
            mode: Mode::System,
            light: "file:gone".into(),
            dark: "slate".into(),
        };
        assert_eq!(a.entry(&themes, true).unwrap().id, "light");
        assert_eq!(a.entry(&themes, false).unwrap().id, "slate");
        // A dark theme named on the light side, as a hand edit could.
        let wrong = Appearance {
            light: "slate".into(),
            ..a
        };
        assert_eq!(wrong.entry(&themes, true).unwrap().id, "light");
    }
}
