use super::*;

/// The left column on this machine: the chosen preset, whether it is folded away, and
/// the groups you opened or closed, and the pinned terminals. The preset, the fold and
/// the pins are kept in `<config>/sidebar`; opened groups last until quit.
#[derive(Default)]
pub(in crate::workbench) struct SidebarPrefs {
    pub preset: String,
    pub collapsed: bool,
    /// 总管's page without the list of what it keeps.
    pub progress_folded: bool,
    /// Open (true) or closed, as you last left each group. A group you never touched
    /// follows its default, which may change with what is in it; one you touched stays
    /// as you left it (storing only "flipped" turned it over when the default moved).
    pub toggled: HashMap<String, bool>,
    /// WASM presets loaded so far, with their last answers.
    pub wasm: super::super::sidebar_wasm::Views,
    /// Terminals whose session sits in 置顶, in the order pinned; dropped when it ends.
    pub pinned: Vec<String>,
    /// The view menu opened from the ≑ beside 会话, where it was opened. Not saved.
    pub view_menu: Option<gpui::Point<gpui::Pixels>>,
    /// 会话优先 narrowed to one space's sessions by clicking its chip; None lists every
    /// space. Not saved: a new launch starts on everything.
    pub space_filter: Option<SpaceFilter>,
    /// The machine (its host in `machines.json`) the column shows alone. Not saved.
    pub machine_scope: Option<String>,
    /// 先不管这台's menu: which machine and where it was opened. Not saved.
    pub machine_menu: Option<(String, gpui::Point<gpui::Pixels>)>,
    pub(in crate::workbench) motion: super::super::sidebar_motion::SidebarMotion,
    pub(in crate::workbench) scroll: ListScroll,
}
impl SidebarPrefs {
    pub fn filtered_space(&self, host: Option<&str>) -> Option<&str> {
        let target = self.space_filter.as_ref()?;
        (target.host.as_deref() == host).then_some(target.id.as_str())
    }

    /// Clicking the same chip again clears the filter without reopening the tab.
    pub fn toggle_filter(&mut self, target: SpaceFilter) -> bool {
        self.space_filter = (self.space_filter.as_ref() != Some(&target)).then_some(target);
        self.space_filter.is_some()
    }

    pub fn discard_unrelated_filter(&mut self, host: Option<&str>, space: Option<&str>) {
        if self.filtered_space(host).is_none_or(|id| Some(id) != space) {
            self.space_filter = None;
        }
    }

    fn path() -> Option<PathBuf> {
        // A test that clicks a toggle must not turn it in the user's own window.
        if cfg!(test) {
            return None;
        }
        crate::ui::status_colors::config_dir().map(|d| d.join("sidebar"))
    }
    pub fn load() -> Self {
        let text = Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        Self::from_text(&text)
    }

    fn from_text(text: &str) -> Self {
        let mut lines = text.lines().map(str::trim);
        let preset = lines.next().unwrap_or_default().to_owned();
        let rest: Vec<&str> = lines.collect();
        Self {
            preset,
            collapsed: rest.contains(&"collapsed"),
            progress_folded: rest.contains(&"progress folded"),
            toggled: HashMap::new(),
            wasm: Default::default(),
            pinned: rest
                .iter()
                .filter_map(|l| l.strip_prefix("pin "))
                .map(str::to_owned)
                .collect(),
            view_menu: None,
            space_filter: None,
            machine_scope: None,
            machine_menu: None,
            motion: Default::default(),
            scroll: Default::default(),
        }
    }
    pub fn apply_preset(&mut self, id: &str) {
        self.preset = id.to_owned();
        // Sections can filter A while the rail remembers B. On returning to a
        // single column only its own chips may narrow it or name a launch target.
        if matches!(
            self.preset().machines,
            presets::Machines::Mixed | presets::Machines::Rail
        ) && self.filtered_space(self.machine_scope.as_deref()).is_none()
        {
            self.space_filter = None;
        }
        self.toggled.clear();
        self.motion.clear_folds();
        self.motion.arrive_plain();
    }
    pub fn save_preset(&self) {
        Self::save_change(|prefs| prefs.preset.clone_from(&self.preset));
    }
    pub fn save_collapsed(&self) {
        Self::save_change(|prefs| prefs.collapsed = self.collapsed);
    }
    pub fn save_progress(&self) {
        Self::save_change(|prefs| prefs.progress_folded = self.progress_folded);
    }
    pub fn save_pins(&self) {
        Self::save_change(|prefs| prefs.pinned.clone_from(&self.pinned));
    }
    /// Best effort: a choice that cannot be written still holds until quit.
    fn save_change(change: impl FnOnce(&mut Self)) {
        if let Some(path) = Self::path() {
            let _ = Self::save_at(&path, change);
        }
    }
    fn save_at(path: &Path, change: impl FnOnce(&mut Self)) -> std::io::Result<()> {
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory)?;
        }
        // Separate window processes share these preferences. Keep the lock across
        // the read and atomic replacement so their edits to other fields survive.
        let lock = fibo_platform::fs::lock_file(&path.with_extension("lock"))?;
        lock.lock()?;
        let mut prefs = match std::fs::read_to_string(path) {
            Ok(text) => Self::from_text(&text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => return Err(error),
        };
        change(&mut prefs);
        let mut body = format!("{}\n", prefs.preset);
        if prefs.collapsed {
            body.push_str("collapsed\n");
        }
        if prefs.progress_folded {
            body.push_str("progress folded\n");
        }
        for terminal in &prefs.pinned {
            body.push_str(&format!("pin {terminal}\n"));
        }
        fibo_platform::fs::write_atomic(path, body.as_bytes())
    }
    pub fn preset(&self) -> &'static Preset {
        presets::find(&self.preset)
    }
    /// Every preset but a plugin's flat list uses the denser look of sidebar-density.html:
    /// the spaces fold into one line, rows carry a state symbol and a time.
    pub fn dense(&self) -> bool {
        self.preset().group != Grouping::Flat
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_id_on_another_machine_selects_instead_of_cancelling() {
        let mut prefs = SidebarPrefs::default();
        for host in [None, Some("far"), Some("studio"), None] {
            let target = SpaceFilter::new(host, "shared");
            assert!(prefs.toggle_filter(target.clone()));
            for other in [None, Some("far"), Some("studio")] {
                assert_eq!(
                    prefs.filtered_space(other),
                    (other == host).then_some("shared")
                );
            }
            prefs.discard_unrelated_filter(host, Some("shared"));
            assert_eq!(prefs.space_filter.as_ref(), Some(&target));
        }
        assert!(!prefs.toggle_filter(SpaceFilter::local("shared".into())));
        assert!(prefs.space_filter.is_none());
        prefs.toggle_filter(SpaceFilter::new(Some("far"), "shared"));
        prefs.discard_unrelated_filter(None, Some("shared"));
        assert!(prefs.space_filter.is_none());
    }

    #[test]
    fn sidebar_windows_save_only_their_changed_field() -> std::io::Result<()> {
        let directory =
            std::env::temp_dir().join(format!("fibo-sidebar-prefs-{}", std::process::id()));
        let path = directory.join("sidebar");
        std::fs::create_dir_all(&directory)?;
        let seed = "recent\npin old\n";
        let load = || std::fs::read_to_string(&path).map(|text| SidebarPrefs::from_text(&text));
        for fold_first in [false, true] {
            std::fs::write(&path, seed)?;
            let mut a = load()?;
            let mut b = load()?;
            let mut old_host = load()?;
            a.preset = "state".into();
            b.collapsed = true;
            old_host.pinned.push("second".into());
            let choose =
                || SidebarPrefs::save_at(&path, |prefs| prefs.preset.clone_from(&a.preset));
            let fold = || SidebarPrefs::save_at(&path, |prefs| prefs.collapsed = b.collapsed);
            if fold_first {
                fold()?;
                choose()?;
            } else {
                choose()?;
                fold()?;
            }
            SidebarPrefs::save_at(&path, |prefs| prefs.pinned.clone_from(&old_host.pinned))?;
            let reopened = load()?;
            assert_eq!(reopened.preset, "state");
            assert!(reopened.collapsed);
            assert_eq!(reopened.pinned, ["old", "second"]);

            // A second selection of the same field is still saved as the latest choice.
            SidebarPrefs::save_at(&path, |prefs| prefs.preset = "recent".into())?;
            assert_eq!(load()?.preset, "recent");
        }
        std::fs::remove_dir_all(directory)?;
        Ok(())
    }
}
