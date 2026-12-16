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
    std::fs::create_dir_all(&folder)?;
    let mut readme = format!(
        "Fibo {} diagnostics, {stamp} local time\n\n",
        env!("CARGO_PKG_VERSION")
    );
    for (name, socket) in machines {
        let dir = folder.join(safe(&name));
        let said = match rpc(&socket, &Request::DiagnosticLogs { bytes: BYTES }) {
            Ok(Reply::Logs(files)) => {
                std::fs::create_dir_all(&dir)?;
                for file in &files {
                    // A file name only: what another computer sends cannot pick a path here.
                    std::fs::write(dir.join(safe(&file.name)), &file.text)?;
                }
                format!("{} files", files.len())
            }
            Ok(Reply::Error(e)) => format!("not sent ({e}); its Fibo may be older than this one"),
            Ok(_) => "not sent: an unexpected reply".to_owned(),
            Err(e) => format!("not reached: {e}"),
        };
        readme.push_str(&format!("{name}: {said}\n"));
    }
    std::fs::write(folder.join("README.txt"), readme)?;
    Ok(folder)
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
