//! Every theme there is: the built-ins and the files in `<config>/themes/`. A file is
//! read when it changes, on a slow timer off the window's thread; drawing never touches
//! this, only the finished palette `appearance` installed.
use super::palette::Palette;
use super::status_colors::config_dir;
use fibo_core::terminal::Scheme;
use fibo_core::theme::{ThemeFile, file_stem};
use fibo_platform::fs::write_atomic;
use gpui::{App, AppContext as _, Global};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How often the folder is looked at: one directory listing, and a stat per file.
const SCAN_EVERY: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub palette: Palette,
    /// The file and what it says; a built-in has none.
    pub file: Option<(PathBuf, ThemeFile)>,
    /// From a plugin: 调整 starts a copy of it, as for a built-in.
    pub read_only: bool,
}
impl Entry {
    pub fn light(&self) -> bool {
        self.palette.term.light
    }
    /// What 调整 starts from: the theme itself, or a built-in as if written out.
    pub fn as_file(&self) -> ThemeFile {
        match &self.file {
            Some((_, file)) if self.read_only => ThemeFile {
                name: t!("{name} 副本", name = self.name),
                ..file.clone()
            },
            Some((_, file)) => file.clone(),
            None => ThemeFile {
                name: t!("{name} 副本", name = self.name),
                bg: self.palette.term.bg,
                fg: self.palette.term.fg,
                ..ThemeFile::default()
            },
        }
    }
    /// The file 保存 writes over; none means a new one.
    pub fn own_file(&self) -> Option<PathBuf> {
        self.file
            .as_ref()
            .filter(|_| !self.read_only)
            .map(|(path, _)| path.clone())
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Themes {
    pub entries: Vec<Entry>,
    /// File name and why, for what could not be read or was partly skipped.
    pub problems: Vec<(String, String)>,
}
impl Global for Themes {}
impl Themes {
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }
    /// One side's themes, built-ins first.
    pub fn side(&self, light: bool) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(move |e| e.light() == light)
    }
    pub fn read(dir: Option<&Path>) -> Self {
        let mut out = Self {
            entries: Scheme::ALL
                .into_iter()
                .map(|scheme| Entry {
                    id: scheme.name().to_owned(),
                    name: fibo_core::i18n::say(scheme.label()).to_owned(),
                    palette: Palette::of_scheme(scheme),
                    file: None,
                    read_only: false,
                })
                .collect(),
            problems: vec![],
        };
        let mut paths: Vec<PathBuf> = dir
            .and_then(|dir| std::fs::read_dir(dir).ok())
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|e| e == "json"))
            .collect();
        paths.sort();
        // Folded into themes at start; still here means it could not be read.
        if dir
            .and_then(Path::parent)
            .is_some_and(|config| config.join("colors.json").is_file())
        {
            out.problems.push((
                "colors.json".to_owned(),
                t!("内容有误，没能并入主题，里面的颜色没有生效").to_owned(),
            ));
        }
        for path in paths {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let id = format!("file:{stem}");
            out.add(path.clone(), id, None);
        }
        for plugin in fibo_core::plugin::report()
            .iter()
            .filter_map(|found| found.result.as_ref().ok())
        {
            for path in plugin.files(fibo_core::plugin::Kind::Themes) {
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                let id = format!("plugin:{}/{stem}", plugin.id);
                out.add(path.clone(), id, Some(&plugin.dir));
            }
        }
        out
    }
    /// One theme file. `plugin` is the folder of the plugin shipping it: its picture lives
    /// there, and its file is not the user's to write over.
    fn add(&mut self, path: PathBuf, id: String, plugin: Option<&Path>) {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let shown = path.file_name().unwrap_or_default().to_string_lossy();
        let parsed = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| ThemeFile::parse(&text, &stem));
        let mut file = match parsed {
            Ok(file) => file,
            Err(error) => {
                self.problems.push((shown.to_string(), error));
                return;
            }
        };
        if let (Some(dir), Some(image)) = (plugin, file.material.image.as_mut())
            && Path::new(&image.path).is_relative()
        {
            image.path = dir.join(&image.path).to_string_lossy().into_owned();
        }
        if let Some(problem) = file.missing_image(&super::backdrop::base()) {
            file.problems.push(problem);
        }
        if !file.problems.is_empty() {
            self.problems
                .push((shown.to_string(), file.problems.join(t!("；"))));
        }
        self.entries.push(Entry {
            id,
            name: file.name.clone(),
            palette: Palette::of_file(&file),
            read_only: plugin.is_some(),
            file: Some((path.clone(), file)),
        });
    }
}
pub fn dir() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("themes"))
}
/// What says the folder changed: each file's name, time and size, its pictures included.
fn signature(dir: &Path) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
    let mut out: Vec<_> = [dir.to_owned(), dir.join("images")]
        .iter()
        .flat_map(std::fs::read_dir)
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            Some((entry.path(), meta.modified().ok(), meta.len()))
        })
        .collect();
    out.sort();
    out
}
/// Read the folder again now; a theme just saved shows without waiting for the timer.
pub fn reload(cx: &mut App) {
    let themes = Themes::read(dir().as_deref());
    cx.set_global(themes);
    let refreshed = super::appearance::apply_changed(cx);
    crate::set_menus(cx);
    if !refreshed {
        cx.refresh_windows();
    }
}
/// Load the themes and keep them current while the app runs.
/// The 3 s directory scan runs completely off the UI thread and wakes the main thread
/// only when the folder's signature actually changes.
pub fn start(cx: &mut App) {
    let folder = dir();
    cx.set_global(Themes::read(folder.as_deref()));
    let Some(folder) = folder else { return };
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    let executor = cx.background_executor().clone();
    cx.background_spawn(async move {
        let mut seen = signature(&folder);
        loop {
            executor.timer(SCAN_EVERY).await;
            let now = signature(&folder);
            if now != seen {
                seen = now;
                if tx.unbounded_send(()).is_err() {
                    break;
                }
            }
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        use futures::StreamExt;
        while rx.next().await.is_some() {
            cx.update(reload);
        }
    })
    .detach();
}
/// Write a theme: over its own file, or to a new one named after it. Returns its id.
pub fn save(file: &ThemeFile, over: Option<&Path>) -> Result<String, String> {
    let folder = dir().ok_or(t!("找不到配置目录"))?;
    std::fs::create_dir_all(&folder)
        .map_err(|e| t!("无法创建 {path}：{e}", path = folder.display(), e))?;
    let path = over.map_or_else(
        || free_path(&folder, &file_stem(&file.name)),
        Path::to_owned,
    );
    write_atomic(&path, file.to_json().as_bytes())
        .map_err(|e| t!("无法保存 {path}：{e}", path = path.display(), e))?;
    Ok(format!(
        "file:{}",
        path.file_stem().unwrap_or_default().to_string_lossy()
    ))
}
fn free_path(folder: &Path, stem: &str) -> PathBuf {
    let plain = folder.join(format!("{stem}.json"));
    if !plain.exists() {
        return plain;
    }
    (2..)
        .map(|n| folder.join(format!("{stem}-{n}.json")))
        .find(|path| !path.exists())
        .unwrap_or(plain)
}
/// A picture copied into the themes folder; returns the path a theme names it by.
pub fn keep_picture(from: &Path) -> Result<String, String> {
    keep_picture_in(&dir().ok_or(t!("找不到配置目录"))?, from)
}
/// The same picture again reuses its copy; another one with the same name gets its own, so
/// a theme's picture never changes because another theme chose a file with that name.
fn keep_picture_in(themes: &Path, from: &Path) -> Result<String, String> {
    let folder = themes.join("images");
    std::fs::create_dir_all(&folder)
        .map_err(|e| t!("无法创建 {path}：{e}", path = folder.display(), e))?;
    let name = Path::new(from.file_name().ok_or(t!("这不是一个文件"))?);
    let bytes = std::fs::read(from)
        .map_err(|e| t!("读不了 {display}：{e}", display = from.display(), e))?;
    let (stem, extension) = (
        name.file_stem().unwrap_or_default().to_string_lossy(),
        name.extension()
            .map_or(String::new(), |e| format!(".{}", e.to_string_lossy())),
    );
    let candidates = std::iter::once(name.to_string_lossy().into_owned())
        .chain((2..).map(|n| format!("{stem}-{n}{extension}")));
    for candidate in candidates {
        let to = folder.join(&candidate);
        let same = match std::fs::read(&to) {
            Ok(there) if there == bytes => true,
            Ok(_) => continue,
            Err(_) => false,
        };
        if !same {
            write_atomic(&to, &bytes)
                .map_err(|e| t!("无法复制到 {path}：{e}", path = to.display(), e))?;
        }
        return Ok(format!("images/{candidate}"));
    }
    Err(t!("找不到可用的文件名").to_owned())
}
/// A theme or an iTerm2 preset from anywhere, as a theme file ready to save.
pub fn import(path: &Path) -> Result<ThemeFile, String> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let text = std::fs::read_to_string(path).map_err(|e| t!("读不了这个文件：{e}", e))?;
    if path.extension().is_some_and(|e| e == "itermcolors") {
        ThemeFile::from_itermcolors(&text, &stem)
    } else {
        ThemeFile::parse(&text, &stem)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_ins_come_first_and_a_broken_file_is_named() {
        let dir = std::env::temp_dir().join(format!("fibo-themes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("sea.json"),
            r##"{"name":"深海","bg":"#0f1c2e","fg":"#d5dfef","ui":{"wobble":"#000000"}}"##,
        )
        .unwrap();
        std::fs::write(dir.join("day.json"), r##"{"bg":"#fdfdf8","fg":"#222222"}"##).unwrap();
        std::fs::write(dir.join("bad.json"), "{").unwrap();
        std::fs::write(dir.join("note.txt"), "x").unwrap();
        let themes = Themes::read(Some(&dir));
        assert_eq!(themes.entries[0].id, "dark");
        assert_eq!(themes.entries.len(), Scheme::ALL.len() + 2);
        let sea = themes.get("file:sea").unwrap();
        assert_eq!(sea.name, "深海");
        assert!(!sea.light());
        assert!(themes.get("file:day").unwrap().light());
        assert_eq!(themes.side(true).count(), 2);
        assert_eq!(themes.problems.len(), 2, "{:?}", themes.problems);
        assert_eq!(signature(&dir).len(), 4);
        std::fs::remove_dir_all(&dir).unwrap();
    }
    /// What a theme costs off the drawing path. `--ignored --nocapture` in release.
    #[test]
    #[ignore = "prints timings"]
    fn costs() {
        use std::time::Instant;
        let dir = std::env::temp_dir().join(format!("fibo-cost-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in 0..50 {
            std::fs::write(
                dir.join(format!("t{n}.json")),
                r##"{"bg":"#0f1c2e","fg":"#d5dfef","ui":{"sidebar":"#0b1522","border":"#23344d"},"ansi":{"red":"#e5534b"}}"##,
            )
            .unwrap();
        }
        let file = ThemeFile::parse(
            r##"{"bg":"#0f1c2e","fg":"#d5dfef","ui":{"sidebar":"#0b1522"}}"##,
            "x",
        )
        .unwrap();
        let t = Instant::now();
        for _ in 0..10_000 {
            std::hint::black_box(Palette::of_file(std::hint::black_box(&file)));
        }
        println!("Palette::of_file: {:?} each", t.elapsed() / 10_000);
        let t = Instant::now();
        for _ in 0..100 {
            std::hint::black_box(signature(&dir));
        }
        println!("signature, 50 files: {:?} each", t.elapsed() / 100);
        let t = Instant::now();
        for _ in 0..100 {
            std::hint::black_box(Themes::read(Some(&dir)));
        }
        println!("Themes::read, 50 files: {:?} each", t.elapsed() / 100);
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn a_picture_with_a_taken_name_gets_its_own_copy() {
        let root = std::env::temp_dir().join(format!("fibo-keep-{}", std::process::id()));
        let (themes, a, b) = (root.join("themes"), root.join("a"), root.join("b"));
        for dir in [&themes, &a, &b] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(a.join("sea.png"), "first").unwrap();
        std::fs::write(b.join("sea.png"), "second").unwrap();
        let keep = |from: &Path| keep_picture_in(&themes, &from.join("sea.png")).unwrap();
        assert_eq!(keep(&a), "images/sea.png");
        assert_eq!(
            keep(&a),
            "images/sea.png",
            "the same picture reuses its copy"
        );
        assert_eq!(keep(&b), "images/sea-2.png");
        assert_eq!(keep(&b), "images/sea-2.png");
        let first = std::fs::read(themes.join("images/sea.png")).unwrap();
        assert_eq!(first, b"first");
        std::fs::write(themes.join("images/new.png"), "x").unwrap();
        assert_eq!(
            signature(&themes).len(),
            4,
            "the scan sees the pictures and the folder"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn a_built_in_is_copied_under_a_new_name() {
        let themes = Themes::read(None);
        let file = themes.get("slate").unwrap().as_file();
        assert_eq!(file.name, "蓝灰 副本");
        assert_eq!((file.bg, file.fg), (Scheme::Slate.bg(), Scheme::Slate.fg()));
    }
}
