//! What installing does beyond copying: what a package is checked for and said to do, how it
//! is swapped in, and what is kept of where it came from (see `market`).
use super::*;
use std::{fs, io};

/// A package fetched and checked, waiting to be swapped in. Dropping it discards it.
#[derive(Debug)]
pub struct Prepared {
    pub(super) stage: Option<PathBuf>,
    pub(super) plugins: PathBuf,
    pub(super) offer: Offer,
    pub(super) previous: Option<plugin::PluginTarget>,
    pub(super) confirmation: String,
    pub(super) enabled: bool,
    /// What it will do once installed, read from the package.
    pub disclosure: Vec<String>,
    /// What it can do that the installed version cannot; empty on a first install.
    pub added: Vec<String>,
    /// What replacing the installed copy would lose or change hands.
    pub replacing: Vec<String>,
    /// Whether to confirm first: it runs commands, or an update adds to what it runs.
    pub must_ask: bool,
}
impl Drop for Prepared {
    fn drop(&mut self) {
        if let Some(stage) = self.stage.take() {
            let _ = std::fs::remove_dir_all(stage);
        }
    }
}
pub(crate) fn digest(value: &impl Serialize) -> String {
    sha256(&serde_json::to_vec(value).expect("plugin facts are strings, bytes and numbers"))
}

impl Offer {
    /// The listing the window chose, including file hashes and publisher. A different
    /// catalog path or an extra historical version doesn't change this package.
    pub fn fingerprint(&self) -> String {
        let e = &self.entry;
        let publisher = match &self.publisher {
            Publisher::Official => None,
            Publisher::Signed { name, .. } => Some(name.clone()),
            Publisher::Unsigned => Some(self.origin_key()),
        };
        digest(&(
            &e.id,
            &e.version,
            &e.name,
            &e.description,
            &e.provides,
            &e.touches,
            e.network,
            e.mooring,
            &e.files,
            publisher,
            self.publisher.key(),
        ))
    }
}

impl Prepared {
    pub fn offer(&self) -> &Offer {
        &self.offer
    }
    pub fn confirmation(&self) -> &str {
        &self.confirmation
    }
    /// A successful commit leaves this switch in place. Changing it invalidates the review.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Both before asking and under the install lock. Bind the question to this copy
    /// and what would be lost or run, never to unrelated plugins in the same directory.
    pub(super) fn review(&mut self, p: &Plugin) -> Result<Option<PathBuf>, String> {
        let (plugins, offer) = (&self.plugins, &self.offer);
        let e = &offer.entry;
        self.enabled = !plugin::disabled(plugins)
            .map_err(|e| e.to_string())?
            .contains(&e.id);
        no_conflict(plugins, p)?;
        let old = plugin::discover(plugins)
            .into_iter()
            .find(|f| f.result.as_ref().is_ok_and(|o| o.id == e.id));
        self.previous = old.as_ref().map(|f| f.target.clone());
        let old = old.and_then(|f| f.result.ok());
        self.added = old.as_ref().map(|o| added(o, p)).unwrap_or_default();
        self.replacing = old
            .as_ref()
            .map(|o| replacing(plugins, o, p, e, offer))
            .unwrap_or_default();
        // Nothing vouches for a first install from outside: say who it is, or that nobody says.
        if old.is_none() {
            self.replacing.extend(match &offer.publisher {
                Publisher::Official => None,
                Publisher::Signed { .. } => Some(t!(
                    "发布者：{who}，第一次见到这个密钥，以后换了会问你",
                    who = offer.publisher.said()
                )),
                Publisher::Unsigned => {
                    Some(t!("这个目录没有签名，不能确认文件是谁发的").to_owned())
                }
            });
        }
        self.must_ask = !self.replacing.is_empty()
            || match &old {
                None => runs_commands(&p.provides),
                Some(_) => !self.added.is_empty(),
            };
        self.confirmation = digest(&(
            offer.fingerprint(),
            &self.previous,
            old.as_ref().map(declared),
            self.enabled,
            self.must_ask,
            &self.added,
            &self.replacing,
            &self.disclosure,
        ));
        Ok(old.map(|o| o.dir))
    }

    /// What to tell someone before they confirm, one line each.
    pub fn lines(&self) -> Vec<String> {
        let what = if self.added.is_empty() {
            &self.disclosure
        } else {
            &self.added
        };
        self.replacing.iter().chain(what).cloned().collect()
    }
    /// Swaps it in as `<plugins>/<id>`, replacing the copy reviewed above,
    /// and runs its setup. Only a setup that worked makes it the installed version: when an
    /// update's fails, the old version comes back; when a first install's fails, it stays
    /// but off. Either way what the failed setup managed is undone as far as its teardown
    /// can, and no failure is called installed.
    pub fn commit(mut self) -> Result<PathBuf, String> {
        use crate::setup::Phase;
        let (plugins, id) = (self.plugins.clone(), self.offer.entry.id.clone());
        let _held = plugin::lock(&plugins)?;
        let stage = self.stage.as_ref().ok_or(t!("已经装过了"))?;
        for f in &self.offer.entry.files {
            let bytes = fs::read(stage.join(&f.path)).map_err(|e| e.to_string())?;
            self.offer.verify(f, &bytes)?;
        }
        let staged = plugin::check(stage)?;
        let shown = self.confirmation.clone();
        let target = self.review(&staged)?;
        if self.confirmation != shown {
            return Err(t!("插件版本、开关或确认内容已变化，请重新检查后再安装").into());
        }
        let stage = self.stage.take().expect("checked above");
        let discard = |err: String| {
            let _ = std::fs::remove_dir_all(&stage);
            err
        };
        let target = match target {
            Some(dir) => dir,
            // `<id>` may hold another plugin (an example copied and renamed) or a broken
            // one someone is writing: never delete it to make room.
            None if plugins.join(&id).exists() => {
                return Err(discard(t!(
                    "{path} 已被别的东西占用（不是插件 {id}），没有安装；把它移走或改名后再装",
                    path = plugins.join(&id).display(),
                    id
                )));
            }
            None => plugins.join(&id),
        };
        let on = self.enabled;
        let had = target.exists();
        let provides_setup =
            |dir: &Path| plugin::check(dir).is_ok_and(|p| p.provides.contains(&Kind::Setup));
        let pending = PendingInstall {
            target: target
                .file_name()
                .expect("plugin directory name")
                .to_owned(),
            replaced: had,
            new_setup: on && provides_setup(&stage),
            old_setup: on && had && provides_setup(&target),
        };
        let install = pending_dir(&plugins, &id);
        pending
            .begin(&install)
            .map_err(|err| discard(t!("装不进 {path}：{err}", path = target.display(), err)))?;
        let old = install.join("old");
        let rollback = |err: String| match pending.rollback(&plugins, &id, &install) {
            Ok(()) if had => t!("没有更新，旧版还在：{err}", err),
            Ok(()) => err,
            Err(e) if had => t!(
                "{err}；旧版也没能放回去（{e}）：{old}",
                err,
                e,
                old = old.display()
            ),
            Err(e) => t!("{err}；也没能停用它：{e}", err, e),
        };

        // The update drops its setup: this is the last time the old teardown exists.
        if pending.old_setup
            && !pending.new_setup
            && let Err(err) = crate::setup::run(&plugins, &target, Phase::Teardown)
        {
            let _ = finish_install(&install);
            return Err(discard(t!(
                "没有更新：新版本不再带安装步骤，要先撤回旧版做的事，但 {err}",
                err
            )));
        }
        if had && let Err(err) = fs::rename(&target, &old) {
            return Err(discard(rollback(t!(
                "换不掉旧的 {path}：{err}",
                path = target.display(),
                err
            ))));
        }
        if let Err(err) = fs::rename(&stage, &target) {
            return Err(discard(rollback(t!(
                "装不进 {path}：{err}",
                path = target.display(),
                err
            ))));
        }
        if pending.new_setup
            && let Err(err) = crate::setup::run(&plugins, &target, Phase::Setup)
        {
            return Err(if had {
                rollback(err)
            } else {
                rollback(t!(
                    "装上了但没有启用：{err}；修好后在 设置 › 插件 里打开可以重试",
                    err
                ))
            });
        }
        // Removing the record is the commit point. Only then can the previous files go.
        finish_install(&install)
            .map_err(|err| rollback(t!("装不进 {path}：{err}", path = target.display(), err)))?;
        self.save_source();
        Ok(target)
    }
    /// Keeps where it came from, for the next time something offers to replace it.
    fn save_source(&self) {
        let e = &self.offer.entry;
        let source = InstalledFrom {
            from: self.offer.origin_key(),
            files: e.files.iter().map(|f| f.path.clone()).collect(),
            hashes: (e.files.iter())
                .map(|f| (f.path.clone(), f.sha256.clone()))
                .collect(),
            key: self.offer.publisher.key(),
        };
        if let Err(error) = write_source(&self.plugins, &e.id, &source) {
            eprintln!("plugin {}: failed to save {SOURCE_FILE}: {error}", e.id);
        }
    }
}

fn write_source(plugins: &Path, id: &str, source: &InstalledFrom) -> io::Result<()> {
    let data = crate::setup::data_dir(plugins, id);
    fibo_platform::fs::create_private_dir(&data)?;
    let bytes = serde_json::to_vec_pretty(source).map_err(io::Error::other)?;
    fibo_platform::fs::write_private(&data.join(SOURCE_FILE), &bytes)
}

/// Where an installed plugin came from, kept in its data directory.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledFrom {
    /// `OFFICIAL`, or the catalog's address.
    pub from: String,
    /// The files that package listed; anything else in its directory is somebody's own.
    pub files: Vec<String>,
    /// Each file's SHA-256 as installed. Empty in a record from before 2026-12-22.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub hashes: std::collections::BTreeMap<String, String>,
    /// The key it was signed with: a later version signed by another is asked about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}
pub(super) const SOURCE_FILE: &str = "source.json";
/// This repository's catalog, whichever way it arrived: shipped with the app or fetched.
pub(super) const OFFICIAL: &str = tk!("官方目录");

/// Every file under `dir`, relative to it; hidden ones are nobody's plugin file.
fn files_under(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, at: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(at).into_iter().flatten().flatten() {
            let path = e.path();
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
            } else if let Ok(rel) = path.strip_prefix(root) {
                out.push(rel.to_string_lossy().into_owned());
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// What replacing `old` with this package would lose or change hands: it came from somewhere
/// else, it is somebody's own under the same id, or its directory has files no package put
/// there. Each is a reason to ask, whatever the package does.
pub(super) fn replacing(
    plugins: &Path,
    old: &Plugin,
    new: &Plugin,
    entry: &Entry,
    offer: &Offer,
) -> Vec<String> {
    let from = offer.origin_key();
    let recorded: Option<InstalledFrom> =
        std::fs::read(crate::setup::data_dir(plugins, &old.id).join(SOURCE_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok());
    let mut out = Vec::new();
    if let Some(r) = &recorded {
        // Moving between the official keys is the same publisher.
        let still_official = offer.publisher == Publisher::Official
            && r.key.as_deref().is_some_and(|k| OFFICIAL_KEYS.contains(&k));
        match (&r.key, offer.publisher.key()) {
            // The serious one, whatever the address says.
            (Some(was), Some(now)) if now != *was && !still_official => out.push(t!(
                "发布者变了：原来的密钥是 {was}，这次是 {now}",
                was = Publisher::fingerprint(was),
                now = Publisher::fingerprint(&now),
            )),
            (Some(was), None) if !still_official => out.push(t!(
                "发布者变了：原来的密钥是 {was}，这次没有签名",
                was = Publisher::fingerprint(was),
            )),
            (Some(_), Some(_)) => {}
            _ if r.from != from => {
                out.push(t!(
                    "来源变了：原来来自 {was}，这次来自 {from}",
                    was = crate::i18n::say(&r.from),
                    from = crate::i18n::say(&from),
                ));
            }
            _ => {}
        }
    }
    if old.name != new.name {
        out.push(t!(
            "这是另一个名字的插件：「{old}」换成「{new}」",
            old = old.name,
            new = new.name
        ));
    }
    let keeps = |f: &String| {
        entry.files.iter().any(|e| &e.path == f)
            || recorded.as_ref().is_some_and(|r| r.files.contains(f))
    };
    let own: Vec<String> = files_under(&old.dir)
        .into_iter()
        .filter(|f| !keeps(f))
        .collect();
    if !own.is_empty() {
        out.push(t!(
            "目录里这些文件不是包里的，换掉后就没了：{files}",
            files = own.join(t!("、"))
        ));
    }
    let edited = edited(plugins, old, entry, recorded.as_ref());
    if !edited.is_empty() {
        out.push(t!(
            "这些文件和装上时不一样或无法确认，换掉后里面的改动就没了：{files}",
            files = edited.join(t!("、"))
        ));
    }
    out
}

/// The installed files this package would overwrite whose words may be somebody's own: not
/// what was installed, and not what the package brings either. A record without hashes only
/// knows when it was written; without any record nothing vouches for them.
fn edited(
    plugins: &Path,
    old: &Plugin,
    entry: &Entry,
    recorded: Option<&InstalledFrom>,
) -> Vec<String> {
    let installed_at = || {
        let record = crate::setup::data_dir(plugins, &old.id).join(SOURCE_FILE);
        fs::metadata(record).and_then(|m| m.modified()).ok()
    };
    files_under(&old.dir)
        .into_iter()
        .filter(|f| {
            let incoming = entry.files.iter().find(|e| &e.path == f);
            // A file neither lists is already named above as not the package's.
            if incoming.is_none() && !recorded.is_some_and(|r| r.files.contains(f)) {
                return false;
            }
            let path = old.dir.join(f);
            let Ok(now) = fs::read(&path).map(|bytes| sha256(&bytes)) else {
                return true;
            };
            if incoming.is_some_and(|e| e.sha256.eq_ignore_ascii_case(&now)) {
                return false;
            }
            match recorded {
                Some(r) if !r.hashes.is_empty() => {
                    !(r.hashes.get(f)).is_some_and(|was| was.eq_ignore_ascii_case(&now))
                }
                Some(_) => {
                    let changed = fs::metadata(&path).and_then(|m| m.modified()).ok();
                    changed.is_none() || changed > installed_at()
                }
                None => true,
            }
        })
        .collect()
}

const PENDING_DIR: &str = ".pending-install-";
const RECORD: &str = "pending.json";

fn pending_dir(plugins: &Path, id: &str) -> PathBuf {
    plugins.join(format!("{PENDING_DIR}{id}"))
}

pub(crate) fn install_pending(plugins: &Path, id: &str) -> bool {
    pending_dir(plugins, id)
        .join(RECORD)
        .try_exists()
        .unwrap_or(true)
}

#[derive(Deserialize, Serialize)]
struct PendingInstall {
    target: std::ffi::OsString,
    replaced: bool,
    new_setup: bool,
    old_setup: bool,
}

impl PendingInstall {
    fn begin(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir(dir)?;
        let written = serde_json::to_vec(self)
            .map_err(io::Error::other)
            .and_then(|bytes| fibo_platform::fs::write_private(&dir.join(RECORD), &bytes));
        if written.is_err() {
            let _ = fs::remove_dir_all(dir);
        }
        written
    }

    /// Repeatable after a process interruption. The old copy is kept while the record exists.
    fn rollback(&self, plugins: &Path, id: &str, dir: &Path) -> io::Result<()> {
        use crate::setup::Phase;
        let name = Path::new(&self.target);
        if name.file_name() != Some(name.as_os_str())
            || self.target.to_string_lossy().starts_with('.')
        {
            return Err(io::Error::other("invalid plugin recovery directory"));
        }
        let target = plugins.join(name);
        let old = dir.join("old");
        let has_target = entry_exists(&target)?;
        let has_backup = entry_exists(&old)?;
        let check_target = || {
            let found = plugin::check(&target).map_err(io::Error::other)?;
            if found.id == id {
                Ok(())
            } else {
                Err(io::Error::other(
                    "plugin recovery found another plugin at its target",
                ))
            }
        };
        let run = |phase| {
            if let Err(error) = crate::setup::run(plugins, &target, phase) {
                eprintln!("plugin {id}: installation recovery {phase:?}: {error}");
            }
        };
        if has_backup {
            if has_target {
                check_target()?;
                if self.new_setup {
                    run(Phase::Teardown);
                }
                fs::rename(&target, dir.join("discarded"))?;
            }
            fs::rename(&old, &target)?;
        }
        if self.replaced {
            check_target()?;
            if self.old_setup {
                run(Phase::Setup);
            }
        } else if has_target {
            check_target()?;
            if self.new_setup {
                run(Phase::Teardown);
            }
            plugin::mark_off(plugins, id)?;
        }
        finish_install(dir)
    }
}

// A saved plugin directory may be a link that only resolves in its original position.
fn entry_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

fn finish_install(dir: &Path) -> io::Result<()> {
    fs::remove_file(dir.join(RECORD))?;
    let _ = fs::remove_dir_all(dir);
    Ok(())
}

/// Clears what an install interrupted by a crash left and puts back incomplete replacements.
pub fn recover(plugins: &Path) {
    let alive = |pid: &str| {
        pid.parse::<i32>()
            .is_ok_and(|p| p != std::process::id() as i32 && fibo_platform::process::exists(p))
    };
    let Ok(_held) = plugin::lock(plugins) else {
        return;
    };
    for e in std::fs::read_dir(plugins).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(id) = name
            .strip_prefix(PENDING_DIR)
            .filter(|id| plugin::valid_id(id))
        {
            let dir = e.path();
            if !e.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            let restored = match fs::read(dir.join(RECORD)) {
                Ok(bytes) => serde_json::from_slice::<PendingInstall>(&bytes)
                    .map_err(io::Error::other)
                    .and_then(|record| record.rollback(plugins, id, &dir)),
                // Either the install finished or the directory was made before anything changed.
                Err(err) if err.kind() == io::ErrorKind::NotFound => fs::remove_dir_all(&dir),
                Err(err) => Err(err),
            };
            if let Err(error) = restored {
                eprintln!("plugin {id}: interrupted installation: {error}");
            }
        } else if let Some(rest) = name.strip_prefix(".installing-") {
            let mut parts = rest.rsplitn(3, '-');
            let (_n, pid) = (parts.next(), parts.next());
            if !pid.is_some_and(alive) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        } else if let Some(rest) = name.strip_prefix(".replaced-")
            && let Some((id, pid)) = rest.rsplit_once('-')
            && !alive(pid)
        {
            let back = plugins.join(id);
            match entry_exists(&back) {
                Ok(false) => {
                    if let Err(error) = fs::rename(e.path(), &back) {
                        eprintln!("plugin {id}: interrupted installation: {error}");
                    }
                }
                Ok(true) => {
                    // Older installers left no evidence that setup finished.
                    eprintln!(
                        "plugin {id}: keeping previous copy in {}",
                        e.path().display()
                    );
                }
                Err(error) => eprintln!("plugin {id}: interrupted installation: {error}"),
            }
        }
    }
}

/// Every file of the kinds it provides through the loader that will read it.
pub(super) fn loadable(p: &Plugin) -> Result<(), String> {
    let home = fibo_platform::dirs::home().unwrap_or_default();
    for kind in &p.provides {
        for loaded in plugin::load_kind(*kind, kind.files(&p.dir), &home) {
            if let Err(why) = loaded.result {
                let file = loaded
                    .file
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                return Err(t!(
                    "{id} 的 {file} 加载不了，没有安装：{why}",
                    id = p.id,
                    file,
                    why
                ));
            }
        }
    }
    // Loading skips an event a newer Fibo may know, so an installed plugin keeps working.
    // A hook left with no event never fires: installing that is a mistake, whichever it is.
    for h in crate::hook::load(p.files(Kind::Hooks)).0 {
        if h.on.is_empty() {
            return Err(t!(
                "{id} 的 hook {hook} 没有这个版本认识的事件（{events}），没有安装",
                id = p.id,
                hook = h.id,
                events = h.skipped.join(t!("、"))
            ));
        }
    }
    Ok(())
}

/// Actions and sidebar presets are named from elsewhere (a switch's file, the choice of
/// sidebar), so their ids stay global. A package reusing one is refused here, rather than
/// breaking whichever plugin happens to load second.
pub(super) fn no_conflict(plugins: &Path, p: &Plugin) -> Result<(), String> {
    let home = fibo_platform::dirs::home().unwrap_or_default();
    for kind in [Kind::Actions, Kind::Sidebar] {
        if !p.provides.contains(&kind) {
            continue;
        }
        let mut files: Vec<PathBuf> = plugin::discover(plugins)
            .into_iter()
            .filter_map(|f| f.result.ok())
            .filter(|o| o.id != p.id)
            .flat_map(|o| o.files(kind))
            .collect();
        let own = kind.files(&p.dir);
        files.extend(own.iter().cloned());
        for loaded in plugin::load_kind(kind, files, &home) {
            if own.contains(&loaded.file)
                && let Err(why) = loaded.result
            {
                return Err(t!("{id} 和已装的插件冲突，没有安装：{why}", id = p.id, why));
            }
        }
    }
    Ok(())
}

/// The commands and webhook addresses a plugin declares, as written.
fn declared(p: &Plugin) -> (Vec<String>, Vec<String>) {
    let home = fibo_platform::dirs::home().unwrap_or_default();
    let (mut commands, mut webhooks) = (Vec::new(), Vec::new());
    for kind in &p.provides {
        let files = kind.files(&p.dir);
        match kind {
            Kind::Actions => {
                commands.extend(crate::action::load(files).0.into_iter().map(|a| a.command));
            }
            Kind::Hooks => {
                for h in crate::hook::load(files).0 {
                    commands.extend(h.command);
                    webhooks.extend(h.webhook);
                }
            }
            Kind::Decorations => {
                commands.extend(
                    crate::decoration::load(files)
                        .0
                        .into_iter()
                        .map(|d| d.command),
                );
            }
            Kind::Quota => {
                commands.extend(
                    crate::quota::load(files)
                        .0
                        .into_iter()
                        .filter_map(|s| s.command),
                );
            }
            Kind::Setup => {
                for f in files {
                    if let Ok(s) = crate::setup::read(&f) {
                        commands.extend([s.setup, s.teardown]);
                    }
                }
            }
            Kind::Agent => {
                let specs = crate::agent::load_files(files, &home).0;
                for s in specs.into_iter().filter(|s| s.file.is_some()) {
                    commands.extend([s.start, s.resume]);
                }
            }
            Kind::Rules | Kind::Sidebar | Kind::Effects | Kind::Themes => {}
        }
    }
    (commands, webhooks)
}

/// How many declared commands a confirmation lists before saying how many more.
const SHOWN_COMMANDS: usize = 12;

/// What installing this package means, from the package: the kinds' words, then the files
/// it says it changes, whether it goes online, where webhooks post, and the commands
/// themselves. A webhook is going online whatever the manifest says.
pub fn disclosure_of(p: &Plugin) -> Vec<String> {
    let (commands, webhooks) = declared(p);
    let network = if webhooks.is_empty() {
        p.network
    } else {
        Some(true)
    };
    let mut out = disclosure(&p.provides, &p.touches, network);
    for url in &webhooks {
        out.push(t!("把会话标题和回复第一行发到：{url}", url));
    }
    for c in commands.iter().take(SHOWN_COMMANDS) {
        out.push(t!("要跑的命令：{cmd}", cmd = crate::content::short(c, 160)));
    }
    if commands.len() > SHOWN_COMMANDS {
        out.push(t!("还有 {n} 条命令", n = commands.len() - SHOWN_COMMANDS));
    }
    out
}

/// What `new` can do that `old` cannot: what an update has to ask about.
pub(super) fn added(old: &Plugin, new: &Plugin) -> Vec<String> {
    let (old_commands, old_hooks) = declared(old);
    let (new_commands, new_hooks) = declared(new);
    let mut out = Vec::new();
    for k in new.provides.iter().filter(|k| !old.provides.contains(k)) {
        if runs_commands(&[*k]) {
            out.push(t!(
                "这次更新新增了「{kind}」：{what}",
                kind = k.label(),
                what = permissions(&[*k])[0]
            ));
        }
    }
    for t in new.touches.iter().filter(|t| !old.touches.contains(t)) {
        out.push(t!("这次更新新增了要改的文件：{t}", t));
    }
    let online = |p: &Plugin, hooks: &[String]| p.network == Some(true) || !hooks.is_empty();
    if online(new, &new_hooks) && !online(old, &old_hooks) {
        out.push(t!("这次更新开始联网").to_owned());
    }
    for url in new_hooks.iter().filter(|u| !old_hooks.contains(u)) {
        out.push(t!("这次更新新增了发送地址：{url}", url));
    }
    for c in new_commands.iter().filter(|c| !old_commands.contains(c)) {
        out.push(t!(
            "这次更新新增或改了命令：{cmd}",
            cmd = crate::content::short(c, 160)
        ));
    }
    out
}

#[cfg(test)]
mod source_tests {
    use super::*;

    #[test]
    fn write_source_is_atomic_private_and_surfaces_errors() {
        let root = std::env::temp_dir().join(format!(
            "kl-market-source-{}-{}",
            std::process::id(),
            crate::content::now()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let plugins = root.join("plugins");
        let source = InstalledFrom {
            from: "https://example.invalid/catalog.json".into(),
            files: vec!["plugin.json".into()],
            hashes: [("plugin.json".into(), "00".into())].into(),
            key: None,
        };
        write_source(&plugins, "demo", &source).unwrap();
        let data = crate::setup::data_dir(&plugins, "demo");
        let path = data.join(SOURCE_FILE);
        let loaded: InstalledFrom = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(loaded, source);
        assert_eq!(std::fs::read_dir(&data).unwrap().count(), 1);

        // Obstruction surfaces as an error instead of being silently dropped.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(write_source(&plugins, "demo", &source).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }
}
