//! How the app plays 标记完成 (`effects.json`). A plugin names one of the animations the
//! app draws and tunes it; it never draws anything itself, so every style follows the
//! theme and the status colors. Without plugins settings offers only the seal and the
//! fade; 落印, 扫光合上, 化进侧栏 and the faces that turn from `-_-` to a smile come with
//! their plugins. Installing or turning on an
//! effects plugin makes it the animation at once; uninstalling or turning off the one
//! playing goes back to the seal. What settings picks (`~/.config/mooring/complete`: a
//! style name, or `plugin:<id>`) applies at once; nothing ever picked plays the last
//! installed effects plugin, else the built-in seal. Settings › 插件 › 完成动画 lists
//! them all with 试播 and 用这个.
//!
//! ```json
//! {"api": 1, "complete": {"style": "stamp", "duration_ms": 2400, "land": "sidebar"}}
//! ```
//!
//! A face style may carry its own frames under `face` (`crate::face`).
use crate::agent::Loaded;
use crate::face::{Script, Sheet};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The `effects.json` format's major version.
pub const API: u32 = 1;
/// Short enough to be seen, long enough to reach 「留着这个画面」.
pub const MIN_MS: u64 = 600;
pub const MAX_MS: u64 = 4_000;

/// The animations the app can play when a session is marked complete.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    /// The button fills, a seal pops over the pane, the pane fades: the built-in one.
    #[default]
    Seal,
    /// The seal is pressed down with a shockwave and a burst of specks.
    Stamp,
    /// A light sweeps the terminal, then the pane closes onto a line like an eyelid.
    Sweep,
    /// The terminal's text turns into specks that stream into the sidebar.
    Dissolve,
    /// Only a short fade; also what reduced motion plays.
    Fade,
    /// Every face below is typed in the terminal's font, from `- _ -` to `^ — ^`. This
    /// one takes a deep breath, sweats, sighs it out.
    Relief,
    /// Dozes under its z's, opens one eye, then the other, blinks.
    Wake,
    /// Rises over a horizon of underscores like the sun, and the sky warms.
    Sunrise,
    /// A `<3` floats up to it; it smiles, and more of them rise around it.
    Heart,
    /// A sleepy `=- . -=` opens its eyes one by one, waves, and leaves prints.
    Cat,
    /// A cup `c[- _ -]` warms up and smiles, a `<3` over its `~` steam.
    Tea,
    /// Cheers up and hops all the way to its sidebar row.
    Hop,
    /// A rope from the sidebar row hooks the pane and hauls it home as a little card.
    Moor,
    /// The terminal's characters fall, bounce, pile up, and drain into the sidebar.
    Gravity,
    /// The characters spiral into a ball that becomes the check.
    Swirl,
    /// A cursor deletes the screen back to its start and types the session's end.
    Backspace,
    /// An old monitor switching off: a flash, a line, a dot that flies away.
    Crt,
    /// The seal comes down and confetti in the theme's colors bursts out.
    Confetti,
}
impl Style {
    /// What settings offers without any plugin installed.
    pub const BUILTIN: [Self; 2] = [Self::Seal, Self::Fade];
    pub const ALL: [Self; 18] = [
        Self::Seal,
        Self::Stamp,
        Self::Sweep,
        Self::Dissolve,
        Self::Fade,
        Self::Relief,
        Self::Wake,
        Self::Sunrise,
        Self::Heart,
        Self::Cat,
        Self::Tea,
        Self::Hop,
        Self::Moor,
        Self::Gravity,
        Self::Swirl,
        Self::Backspace,
        Self::Crt,
        Self::Confetti,
    ];
    /// The styles that play a face (`crate::face`), which a plugin may draw itself.
    pub const FACES: [Self; 7] = [
        Self::Relief,
        Self::Wake,
        Self::Sunrise,
        Self::Heart,
        Self::Cat,
        Self::Tea,
        Self::Hop,
    ];
    /// The name `effects.json` and the settings file write.
    pub fn name(self) -> &'static str {
        match self {
            Self::Seal => "seal",
            Self::Stamp => "stamp",
            Self::Sweep => "sweep",
            Self::Dissolve => "dissolve",
            Self::Fade => "fade",
            Self::Relief => "relief",
            Self::Wake => "wake",
            Self::Sunrise => "sunrise",
            Self::Heart => "heart",
            Self::Cat => "cat",
            Self::Tea => "tea",
            Self::Hop => "hop",
            Self::Moor => "moor",
            Self::Gravity => "gravity",
            Self::Swirl => "swirl",
            Self::Backspace => "backspace",
            Self::Crt => "crt",
            Self::Confetti => "confetti",
        }
    }
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == text.trim())
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Seal => t!("印章"),
            Self::Stamp => t!("落印"),
            Self::Sweep => t!("扫光合上"),
            Self::Dissolve => t!("化进侧栏"),
            Self::Fade => t!("只淡出"),
            Self::Relief => t!("松口气"),
            Self::Wake => t!("睡醒了"),
            Self::Sunrise => t!("小太阳"),
            Self::Heart => t!("比心"),
            Self::Cat => t!("小猫"),
            Self::Tea => t!("一杯热茶"),
            Self::Hop => t!("蹦回家"),
            Self::Moor => t!("靠岸"),
            Self::Gravity => t!("字往下掉"),
            Self::Swirl => t!("漩涡"),
            Self::Backspace => t!("退格收工"),
            Self::Crt => t!("老显示器关机"),
            Self::Confetti => t!("彩纸"),
        }
    }
    /// What the face styles say after 做完了.
    pub fn greeting(self) -> Option<&'static str> {
        match self {
            Self::Relief => Some(t!("辛苦啦")),
            Self::Wake => Some(t!("起来活动一下吧")),
            Self::Sunrise => Some(t!("今天也很棒")),
            Self::Heart => Some(t!("比个心")),
            Self::Cat => Some(t!("喵～")),
            Self::Tea => Some(t!("歇一会儿吧")),
            Self::Hop => Some(t!("回家啦")),
            _ => None,
        }
    }
    pub fn default_ms(self) -> u64 {
        match self {
            Self::Seal => 1_600,
            Self::Stamp => 2_400,
            Self::Sweep => 2_200,
            Self::Crt => 2_000,
            Self::Dissolve | Self::Swirl | Self::Backspace | Self::Confetti => 2_800,
            Self::Fade => 600,
            Self::Relief
            | Self::Wake
            | Self::Sunrise
            | Self::Heart
            | Self::Cat
            | Self::Tea
            | Self::Hop
            | Self::Moor
            | Self::Gravity => 3_000,
        }
    }
    /// Whether the style ends by flying into the session's sidebar row unless told not to.
    pub fn lands_by_default(self) -> bool {
        !matches!(self, Self::Seal | Self::Fade)
    }
}

/// Where the finished session is shown going when the pane closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Land {
    /// Into its row in the sidebar, which lights up.
    Sidebar,
    /// Nowhere: the pane just goes.
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Complete {
    pub style: Style,
    pub duration: Duration,
    /// Whether it ends in the sidebar; the dissolve's specks always head there.
    pub land: bool,
    /// The frames a plugin drew for a face style, in place of the style's own.
    pub face: Option<&'static Script>,
}
impl Default for Complete {
    fn default() -> Self {
        Self::of(Style::Seal)
    }
}
impl Complete {
    pub fn of(style: Style) -> Self {
        Self {
            style,
            duration: Duration::from_millis(style.default_ms()),
            land: style.lands_by_default(),
            face: None,
        }
    }
    /// The frames it plays, for a face style: its plugin's, else the style's own.
    pub fn drawn_sheet(&self) -> Sheet {
        self.face.map_or_else(
            || crate::face::builtin_sheet(self.style),
            |f| f.sheet().clone(),
        )
    }
    /// What actually plays: reduced motion turns every style into the short fade.
    pub fn played(self, reduce_motion: bool) -> Self {
        if reduce_motion && self.style != Style::Fade {
            Self::of(Style::Fade)
        } else {
            self
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    api: u32,
    #[serde(default)]
    complete: Option<CompleteFile>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompleteFile {
    style: Style,
    #[serde(default)]
    duration_ms: Option<u64>,
    #[serde(default)]
    land: Option<Land>,
    #[serde(default)]
    face: Option<Sheet>,
}

fn read(file: &Path) -> Result<Option<Complete>, String> {
    let bytes = std::fs::read(file).map_err(|e| t!("读不了：{e}", e))?;
    let f: File = serde_json::from_slice(&bytes).map_err(|e| crate::plugin::bad_format(&e))?;
    if f.api != API {
        return Err(t!(
            "动效格式是 api {got}，这个版本只认 api {API}",
            got = f.api,
            API
        ));
    }
    let Some(c) = f.complete else {
        return Ok(None);
    };
    let ms = c.duration_ms.unwrap_or(c.style.default_ms());
    if !(MIN_MS..=MAX_MS).contains(&ms) {
        return Err(t!(
            "duration_ms 要在 {MIN_MS}–{MAX_MS} 之间，写的是 {ms}",
            MIN_MS,
            MAX_MS,
            ms
        ));
    }
    let face = match c.face {
        Some(_) if !Style::FACES.contains(&c.style) => {
            return Err(t!(
                "face 只能配脸的动画，「{style}」没有脸",
                style = c.style.label()
            ));
        }
        Some(sheet) => Some(crate::face::intern(Script::build(sheet, ms as u32)?)),
        None => None,
    };
    Ok(Some(Complete {
        style: c.style,
        duration: Duration::from_millis(ms),
        face,
        land: match c.land {
            Some(l) => l == Land::Sidebar,
            None => c.style.lands_by_default(),
        },
    }))
}

fn describe(c: &Complete) -> String {
    let style = c.style.label();
    let secs = format!("{:.1}", c.duration.as_secs_f32());
    if c.land {
        t!(
            "标记完成时播放「{style}」，{secs} 秒，最后落到侧栏那一行",
            style,
            secs
        )
    } else {
        t!("标记完成时播放「{style}」，{secs} 秒", style, secs)
    }
}

/// One plugin's animation, offered in settings beside the built-in styles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preset {
    /// The plugin's id, which settings saves as `plugin:<id>`.
    pub id: String,
    /// The plugin's name, shown on the choice.
    pub name: String,
    pub complete: Complete,
}

/// The plugin a file belongs to: the loaded plugin whose directory holds it, else the
/// directory's name.
fn owner(file: &Path) -> (String, String) {
    let dir = file.parent().unwrap_or(file);
    if let Some(p) = crate::plugin::report()
        .iter()
        .filter_map(|f| f.result.as_ref().ok())
        .find(|p| p.dir == dir)
    {
        return (p.id.clone(), p.name.clone());
    }
    let name = dir
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    (name.clone(), name)
}

/// Every file that sets the completion animation becomes a preset; a plugin's second file
/// or a preset id already taken is reported, not offered twice.
pub fn load(files: Vec<PathBuf>) -> (Vec<Preset>, Vec<Loaded>) {
    let mut presets: Vec<Preset> = Vec::new();
    let mut report = Vec::new();
    for file in files {
        let result = match read(&file) {
            Ok(Some(c)) => {
                let (id, name) = owner(&file);
                if presets.iter().any(|p| p.id == id) {
                    Err(t!("{id} 已经有一个完成动画，这个没有加进选项", id))
                } else {
                    let preset = Preset {
                        id,
                        name,
                        complete: c,
                    };
                    let did = t!(
                        "{desc}；装上或打开时就换成它，外观 › 标记完成动画里能换回别的",
                        desc = describe(&c)
                    );
                    presets.push(preset);
                    Ok(did)
                }
            }
            Ok(None) => Ok(t!("没有设置任何动效").into()),
            Err(e) => Err(e),
        };
        report.push(Loaded { file, result });
    }
    (presets, report)
}

/// What settings picked: a built-in style or a plugin's preset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Builtin(Style),
    Plugin(String),
}
impl Pick {
    /// The text the settings file holds.
    pub fn name(&self) -> String {
        match self {
            Self::Builtin(s) => s.name().to_owned(),
            Self::Plugin(id) => format!("plugin:{id}"),
        }
    }
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        match text.strip_prefix("plugin:") {
            Some(id) if crate::plugin::valid_id(id) => Some(Self::Plugin(id.to_owned())),
            Some(_) => None,
            None => Style::parse(text).map(Self::Builtin),
        }
    }
}

static EFFECTS: crate::plugin::Slot<(Vec<Preset>, Vec<Loaded>)> = crate::plugin::Slot::new();
static REDUCE_MOTION: AtomicBool = AtomicBool::new(false);
/// What settings picked; None plays the built-in seal.
static PICKED: Mutex<Option<Pick>> = Mutex::new(None);
/// The saved pick file existed at startup but could not be read or parsed; automatic
/// plugin reloads must not overwrite it until the user picks again explicitly.
static PICKED_UNREADABLE: AtomicBool = AtomicBool::new(false);

fn picked_path() -> Option<PathBuf> {
    crate::agent::config_dir().map(|d| d.join("complete"))
}

fn read_saved(path: &Path) -> Result<Option<Pick>, String> {
    let Some(bytes) = crate::state_file::read_if_present(path).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let text = std::str::from_utf8(&bytes)
        .map_err(|e| t!("{path} 格式不对，未改动：{e}", path = path.display(), e))?;
    Pick::parse(text).map(Some).ok_or_else(|| {
        t!(
            "{path} 格式不对，未改动：{e}",
            path = path.display(),
            e = "unknown effect"
        )
    })
}

fn install_from(path: Option<&Path>, presets: &[Preset]) -> (Option<Pick>, bool) {
    match path.map(read_saved) {
        None => (settled(None, presets), false),
        Some(Ok(saved)) => (settled(saved, presets), false),
        Some(Err(e)) => {
            eprintln!("fibo: {e}");
            (None, true)
        }
    }
}

/// Loads the installed plugins' effects once (after `plugin::install`) and what settings
/// picked, and reads the system's reduce-motion setting off the main thread.
pub fn install() {
    EFFECTS.get_or_init(|| load(crate::plugin::files(crate::plugin::Kind::Effects)));
    let path = picked_path();
    let (choice, unreadable) = install_from(path.as_deref(), presets());
    PICKED_UNREADABLE.store(unreadable, Ordering::Relaxed);
    *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = choice;
    std::thread::spawn(|| {
        REDUCE_MOTION.store(fibo_platform::desktop::reduce_motion(), Ordering::Relaxed);
    });
}
/// A style settings no longer offers by itself (picked before it moved into plugins)
/// becomes the installed plugin that plays it, else the seal. Nothing ever picked with
/// effects plugins installed (installed before they took over on install, or while the
/// app was closed) plays the last of them: choosing the seal is saved as `seal`.
fn settled(picked: Option<Pick>, presets: &[Preset]) -> Option<Pick> {
    match picked {
        Some(Pick::Builtin(s)) if !Style::BUILTIN.contains(&s) => presets
            .iter()
            .find(|p| p.complete.style == s)
            .map(|p| Pick::Plugin(p.id.clone())),
        None => presets.last().map(|p| Pick::Plugin(p.id.clone())),
        other => other,
    }
}
/// What to play after the installed effects changed from `before` to `after`: a plugin
/// that just arrived (installed or turned on) takes over; the one playing going away
/// (uninstalled or turned off) falls back to the seal, saved as picked so the next start
/// does not take another installed plugin for never picked. Some(new pick) when it changes.
pub fn follow(picked: Option<&Pick>, before: &[Preset], after: &[Preset]) -> Option<Option<Pick>> {
    if let Some(new) = after
        .iter()
        .rev()
        .find(|p| !before.iter().any(|b| b.id == p.id))
    {
        let pick = Some(Pick::Plugin(new.id.clone()));
        return (picked != pick.as_ref()).then_some(pick);
    }
    match picked {
        Some(Pick::Plugin(id)) if !after.iter().any(|p| &p.id == id) => {
            Some(Some(Pick::Builtin(Style::Seal)))
        }
        _ => None,
    }
}
/// Loads them again after plugins changed (`plugin::reload`), switching to a plugin
/// that just arrived and away from one that left.
pub(crate) fn reload() {
    // Only the app plays and picks; the host never ran `install`.
    let before = EFFECTS.get().map(|(p, _)| p.clone());
    EFFECTS.set(load(crate::plugin::files(crate::plugin::Kind::Effects)));
    let Some(before) = before else {
        return;
    };
    if !PICKED_UNREADABLE.load(Ordering::Relaxed)
        && let Some(pick) = follow(picked().as_ref(), &before, presets())
    {
        let _ = self::pick(pick);
    }
}
/// Every installed plugin's preset, in plugin order.
pub fn presets() -> &'static [Preset] {
    EFFECTS.get().map_or(&[], |(p, _)| p.as_slice())
}
/// What settings picked, if anything.
pub fn picked() -> Option<Pick> {
    PICKED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
fn write_pick(path: &Path, choice: Option<&Pick>) -> Result<(), String> {
    match choice {
        Some(c) => path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| fibo_platform::fs::write_atomic(path, c.name().as_bytes())),
        None => match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
    .map_err(|e| t!("无法保存 {path}：{e}", path = path.display(), e))
}
/// Picks the animation from now on and keeps it for the next start; None is the seal.
pub fn pick(choice: Option<Pick>) -> Result<(), String> {
    let path = picked_path().ok_or(t!("找不到配置目录"))?;
    write_pick(&path, choice.as_ref())?;
    PICKED_UNREADABLE.store(false, Ordering::Relaxed);
    *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = choice;
    Ok(())
}
/// Whether macOS asks for reduced motion, which turns every style into the fade.
pub fn reduce_motion() -> bool {
    REDUCE_MOTION.load(Ordering::Relaxed)
}
/// For the window's performance probe, which measures motion whatever the machine asks:
/// GitHub's macOS runners ask for reduced motion.
pub fn set_reduce_motion(on: bool) {
    REDUCE_MOTION.store(on, Ordering::Relaxed);
}
/// The animation chosen, before reduced motion: a built-in style as the app tunes it, a
/// plugin's preset while that plugin is installed, else the built-in seal.
pub fn chosen(picked: Option<&Pick>, presets: &[Preset]) -> Complete {
    match picked {
        Some(Pick::Builtin(s)) => Complete::of(*s),
        Some(Pick::Plugin(id)) => presets
            .iter()
            .find(|p| &p.id == id)
            .map_or_else(Complete::default, |p| p.complete),
        None => Complete::default(),
    }
}
/// What the picked animation is called: a built-in style's label, else the plugin's
/// animation, or the seal when that plugin is gone.
pub fn picked_label(picked: Option<&Pick>, presets: &[Preset]) -> &'static str {
    chosen(picked, presets).style.label()
}
/// The completion animation to play now.
pub fn complete() -> Complete {
    chosen(picked().as_ref(), presets()).played(reduce_motion())
}
pub fn report() -> &'static [Loaded] {
    EFFECTS.get().map_or(&[], |(_, r)| r.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_files_pick_one_animation_and_report_the_rest() {
        let d = std::env::temp_dir().join(format!("kl-effects-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let write = |name: &str, body: &str| {
            let p = d.join(name);
            std::fs::write(&p, body).unwrap();
            p
        };
        let stamp = write("a.json", r#"{"api":1,"complete":{"style":"stamp"}}"#);
        let sweep = write(
            "b.json",
            r#"{"api":1,"complete":{"style":"sweep","duration_ms":1800,"land":"none"}}"#,
        );
        let long = write(
            "c.json",
            r#"{"api":1,"complete":{"style":"fade","duration_ms":9000}}"#,
        );
        let odd = write("d.json", r#"{"api":1,"complete":{"style":"fireworks"}}"#);
        let empty = write("e.json", r#"{"api":1}"#);

        // All in one directory: one plugin, so only its first preset is offered.
        let (presets, report) = load(vec![stamp.clone(), sweep.clone(), long, odd, empty]);
        assert_eq!(presets.len(), 1);
        let c = presets[0].complete;
        assert_eq!(c.style, Style::Stamp);
        assert_eq!(c.duration, Duration::from_millis(2_400));
        assert!(c.land, "stamp lands in the sidebar unless told not to");
        assert!(report[0].result.as_ref().unwrap().contains("就换成它"));
        assert!(
            report[1]
                .result
                .as_ref()
                .unwrap_err()
                .contains("已经有一个")
        );
        assert!(report[2].result.as_ref().unwrap_err().contains("600–4000"));
        assert!(report[3].result.as_ref().unwrap_err().contains("格式不对"));
        assert!(report[4].result.is_ok());

        let (presets, _) = load(vec![sweep]);
        let c = presets[0].complete;
        assert_eq!(
            (c.style, c.duration, c.land),
            (Style::Sweep, Duration::from_millis(1_800), false)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn reduced_motion_only_fades() {
        let c = Complete::of(Style::Dissolve);
        assert_eq!(c.played(false), c);
        assert_eq!(c.played(true).style, Style::Fade);
        assert!(!c.played(true).land);
    }

    #[test]
    fn only_what_settings_picked_plays_and_a_removed_preset_falls_back() {
        let tuned = Preset {
            id: "slow-sweep".into(),
            name: "慢扫".into(),
            complete: Complete {
                style: Style::Sweep,
                duration: Duration::from_millis(3_000),
                land: false,
                face: None,
            },
        };
        let presets = [tuned.clone()];
        // Without a pick the seal plays; `follow` is what picks a new plugin.
        assert_eq!(chosen(None, &presets), Complete::default());
        assert_eq!(
            chosen(Some(&Pick::Plugin("slow-sweep".into())), &presets),
            tuned.complete
        );
        assert_eq!(
            chosen(Some(&Pick::Builtin(Style::Sweep)), &presets),
            Complete::of(Style::Sweep)
        );
        assert_eq!(
            chosen(Some(&Pick::Plugin("gone".into())), &presets),
            Complete::default()
        );
        for s in Style::ALL {
            assert_eq!(
                Pick::parse(&format!("{}\n", s.name())),
                Some(Pick::Builtin(s))
            );
            let json: Style = serde_json::from_value(serde_json::json!(s.name())).unwrap();
            assert_eq!(json, s);
        }
        let p = Pick::Plugin("slow-sweep".into());
        assert_eq!(Pick::parse(&p.name()), Some(p));
        assert_eq!(Pick::parse("fancy"), None);
        assert_eq!(Pick::parse("plugin:../x"), None);
    }

    #[test]
    fn installing_an_effect_plugin_switches_to_it_and_removing_it_falls_back() {
        let preset = |id: &str, style| Preset {
            id: id.into(),
            name: id.into(),
            complete: Complete::of(style),
        };
        let both = [
            preset("complete-sweep", Style::Sweep),
            preset("complete-dissolve", Style::Dissolve),
        ];
        let (sweep, dissolve) = (&both[..1], &both[1..]);
        let plug = |id: &str| Some(Pick::Plugin(id.into()));
        // Installed (or turned on): it plays from now on.
        assert_eq!(follow(None, &[], sweep), Some(plug("complete-sweep")));
        assert_eq!(
            follow(Some(&Pick::Builtin(Style::Fade)), sweep, &both),
            Some(plug("complete-dissolve"))
        );
        // Nothing arrived or left: what was picked stays, even a plugin not playing.
        assert_eq!(follow(plug("complete-sweep").as_ref(), &both, &both), None);
        assert_eq!(follow(None, &both, &both), None);
        // The one playing uninstalled (or turned off): back to the seal.
        assert_eq!(
            follow(plug("complete-sweep").as_ref(), &both, dissolve),
            Some(Some(Pick::Builtin(Style::Seal)))
        );
        // Another one leaving changes nothing.
        assert_eq!(follow(plug("complete-sweep").as_ref(), &both, sweep), None);
        // A style picked before it moved into plugins.
        assert_eq!(
            settled(Some(Pick::Builtin(Style::Sweep)), &both),
            plug("complete-sweep")
        );
        assert_eq!(settled(Some(Pick::Builtin(Style::Stamp)), &both), None);
        // Never picked: the last installed plugin, else the seal.
        assert_eq!(settled(None, &both), plug("complete-dissolve"));
        assert_eq!(settled(None, &[]), None);
        assert_eq!(
            settled(Some(Pick::Builtin(Style::Seal)), &both),
            Some(Pick::Builtin(Style::Seal))
        );
        assert_eq!(
            settled(Some(Pick::Builtin(Style::Fade)), &both),
            Some(Pick::Builtin(Style::Fade))
        );
    }

    #[test]
    fn install_distinguishes_missing_from_corrupt_and_write_pick_is_atomic() {
        let dir = std::env::temp_dir().join(format!(
            "kl-effect-pick-{}-{}",
            std::process::id(),
            crate::content::now()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("complete");
        let presets = [Preset {
            id: "complete-sweep".into(),
            name: "sweep".into(),
            complete: Complete::of(Style::Sweep),
        }];

        // Absent file means never picked: falls through to last installed preset.
        assert_eq!(
            install_from(Some(&path), &presets),
            (Some(Pick::Plugin("complete-sweep".into())), false)
        );

        // Corrupt file is not treated as missing; returns default fallback and marks unreadable.
        std::fs::write(&path, "not-a-valid-style\n").unwrap();
        assert_eq!(install_from(Some(&path), &presets), (None, true));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "not-a-valid-style\n"
        );

        #[cfg(unix)]
        {
            let link = dir.join("dangling-complete");
            std::os::unix::fs::symlink("missing-target", &link).unwrap();
            assert_eq!(install_from(Some(&link), &presets), (None, true));
            let _ = std::fs::remove_file(&link);
        }

        // Atomic write replaces whole file and leaves no temporaries behind.
        write_pick(&path, Some(&Pick::Builtin(Style::Fade))).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "fade");
        assert_eq!(
            install_from(Some(&path), &presets),
            (Some(Pick::Builtin(Style::Fade)), false)
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
