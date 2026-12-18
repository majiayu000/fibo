//! 导出诊断包 (docs/decisions/2026-12-16-logging.md §8, §9): each computer this window shows
//! sends its own logs, secrets taken out there (`Request::DiagnosticLogs`), into one new
//! folder beside app.log, which is then shown. Nothing is uploaded: the user decides whom to
//! give it to. A computer whose Fibo predates it, or that cannot be reached, gets a line in
//! README.txt saying so.
use super::*;
use fibo_core::protocol::{Reply, Request, rpc};
use std::path::{Path, PathBuf};

/// The end of each log asked for: a day or so of a busy host.
const BYTES: u64 = 256 << 10;

impl Workbench {
    pub(super) fn export_diagnostics(&mut self, cx: &mut Context<Self>) {
        let Some(logs) = fibo_platform::dirs::logs() else {
            return;
        };
        let mut machines = vec![(
            "this-computer".to_owned(),
            self.store.socket().to_path_buf(),
        )];
        for (host, view) in &self.hosts.views {
            machines.push((host.clone(), view.read(cx).store.socket().to_path_buf()));
        }
        let export = cx.background_spawn(async move { export(&logs, machines) });
        cx.spawn(async move |_, cx| match export.await {
            Ok(folder) => {
                cx.update(|cx| cx.reveal_path(&folder));
            }
            Err(e) => log::warn!("export diagnostics: {e}"),
        })
        .detach();
    }
}

fn export(logs: &Path, machines: Vec<(String, PathBuf)>) -> std::io::Result<PathBuf> {
    let now = fibo_core::content::now();
    let t = fibo_platform::clock::local(now);
    let stamp = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    );
    let folder = logs.join(format!("diagnostics-{stamp}"));
    // Paths and machine names are in it: this account's eyes only, as the logs themselves.
    fibo_platform::fs::create_private_dir(&folder)?;
    let mut used = std::collections::HashSet::new();
    let mut readme = format!(
        "Fibo {} diagnostics, {stamp} local time\n\n",
        env!("CARGO_PKG_VERSION")
    );
    for (name, socket) in machines {
        let dir = folder.join(distinct(&mut used, &safe(&name)));
        let said = match rpc(&socket, &Request::DiagnosticLogs { bytes: BYTES }) {
            Ok(Reply::Logs(files)) => {
                fibo_platform::fs::create_private_dir(&dir)?;
                for file in &files {
                    // A file name only: what another computer sends cannot pick a path here.
                    write_private(&dir.join(safe(&file.name)), &file.text)?;
                }
                format!("{} files", files.len())
            }
            Ok(Reply::Error(e)) => format!("not sent ({e}); its Fibo may be older than this one"),
            Ok(_) => "not sent: an unexpected reply".to_owned(),
            Err(e) => format!("not reached: {e}"),
        };
        readme.push_str(&format!("{name}: {said}\n"));
    }
    write_private(&folder.join("README.txt"), &readme)?;
    Ok(folder)
}

fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    fibo_platform::fs::private_file()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?
        .write_all(text.as_bytes())
}

/// Two machines whose names clean up alike (or one called this-computer) each keep a folder.
fn distinct(used: &mut std::collections::HashSet<String>, name: &str) -> String {
    let base = if name.is_empty() { "machine" } else { name };
    let mut pick = base.to_owned();
    let mut n = 2;
    while !used.insert(pick.clone()) {
        pick = format!("{base}-{n}");
        n += 1;
    }
    pick
}

fn safe(name: &str) -> String {
    let kept: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    kept.trim_start_matches('.').to_owned()
}
