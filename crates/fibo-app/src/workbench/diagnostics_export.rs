//! 导出诊断包 (docs/decisions/2026-12-16-logging.md §8, §9). Collect this computer's
//! logs here and ask each open remote computer for its own. All copies are redacted
//! at the source. No files are uploaded.
use super::*;
use fibo_core::delivery::{Settled, attempt};
use fibo_core::protocol::{LogTail, Reply, Request};
use std::path::{Path, PathBuf};

/// The end of each log asked for: a day or so of a busy host.
const BYTES: u64 = 256 << 10;

impl Workbench {
    pub(super) fn export_diagnostics(&mut self, cx: &mut Context<Self>) {
        let Some(logs) = fibo_platform::dirs::logs() else {
            return;
        };
        let socket = self.store.socket();
        let local = self.host.local_runtime(socket);
        let mut remotes = Vec::new();
        if self.host.attached() {
            remotes.push((self.host.name(), socket.to_owned()));
        }
        for (host, view) in &self.hosts.views {
            remotes.push((host.clone(), view.read(cx).store.socket().to_path_buf()));
        }
        let export = cx.background_spawn(async move { export(&logs, local.as_deref(), remotes) });
        cx.spawn(async move |_, cx| match export.await {
            Ok(folder) => {
                cx.update(|cx| cx.reveal_path(&folder));
            }
            Err(e) => log::warn!("export diagnostics: {e}"),
        })
        .detach();
    }
}

fn export(
    logs: &Path,
    local: Option<&Path>,
    remotes: Vec<(String, PathBuf)>,
) -> std::io::Result<PathBuf> {
    let now = fibo_core::content::now();
    let t = fibo_platform::clock::local(now);
    let stamp = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    );
    let folder = logs.join(format!("diagnostics-{stamp}"));
    // Paths and machine names are in it: this account's eyes only, as the logs themselves.
    fibo_platform::fs::create_private_dir(&folder)?;
    let mut used = HashSet::from(["readme.txt".to_owned()]);
    let mut readme = format!(
        "Fibo {} diagnostics, {stamp} local time\n\n",
        env!("CARGO_PKG_VERSION")
    );
    let mut save = |name: &str, files: &[LogTail]| -> std::io::Result<String> {
        let leaf = distinct(&mut used, &safe(name));
        let dir = folder.join(&leaf);
        fibo_platform::fs::create_private_dir(&dir)?;
        for file in files {
            // A file name only: what another computer sends cannot pick a path here.
            write_private(&dir.join(safe(&file.name)), &file.text)?;
        }
        Ok(format!("{leaf}/ (files: {})", files.len()))
    };
    let files = fibo_core::diagnostic_logs::read(local, Some(logs), BYTES);
    let here = save("this-computer", &files)?;
    readme.push_str(&format!("this-computer: {here}\n"));
    for (name, socket) in remotes {
        let said = match attempt(&socket, &Request::DiagnosticLogs { bytes: BYTES }) {
            Settled::Confirmed(Reply::Logs(files)) => save(&name, &files)?,
            Settled::Refused(e) => format!("not sent ({e}); its Fibo may be older than this one"),
            Settled::Confirmed(_) => "not sent: an unexpected reply".to_owned(),
            Settled::Unknown { error, .. } => format!("not reached: {error}"),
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
fn distinct(used: &mut HashSet<String>, name: &str) -> String {
    let base = if name.is_empty() { "machine" } else { name };
    let mut pick = base.to_owned();
    let mut n = 2;
    // The default macOS filesystem treats differently cased spellings as one folder.
    while !used.insert(pick.to_lowercase()) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::protocol::{CONTROL, MAJOR, receive, receive_client_hello, send};
    use std::fs;

    fn serve(socket: &Path, reply: Reply) -> std::thread::JoinHandle<()> {
        let listener = fibo_platform::local::Listener::bind(socket).unwrap();
        std::thread::spawn(move || {
            let mut stream = listener.accept().unwrap();
            receive_client_hello(&mut stream).unwrap().unwrap();
            send(
                &mut stream,
                CONTROL,
                &Reply::Hello {
                    major: MAJOR,
                    instance: "remote".into(),
                    build: Default::default(),
                },
            )
            .unwrap();
            assert!(matches!(
                receive(&mut stream).unwrap(),
                Request::DiagnosticLogs { bytes: BYTES }
            ));
            send(&mut stream, CONTROL, &reply).unwrap();
        })
    }

    #[test]
    fn attached_export_keeps_local_logs_even_without_a_local_service() {
        let logs = std::env::temp_dir().join(format!("fb-diag-{}", std::process::id()));
        let _ = fs::remove_dir_all(&logs);
        fibo_platform::fs::create_private_dir(&logs).unwrap();
        fs::write(
            logs.join("app.log"),
            "local window\npassword=TestValue123\n",
        )
        .unwrap();
        fs::write(logs.join("crash.log"), "local crash\n").unwrap();
        let forward = logs.join("forward");
        let old = logs.join("old");
        let peer = serve(
            &forward,
            Reply::Logs(vec![
                LogTail {
                    name: "host.log".into(),
                    text: "remote host\n".into(),
                },
                LogTail {
                    name: "remote-log.jsonl".into(),
                    text: "remote activity\n".into(),
                },
            ]),
        );
        let older = serve(&old, Reply::Error("unknown variant DiagnosticLogs".into()));
        let folder = export(
            &logs,
            Some(&logs.join("no-service")),
            vec![
                ("This-Computer".into(), forward),
                ("older".into(), old),
                ("offline".into(), logs.join("missing")),
            ],
        )
        .unwrap();
        peer.join().unwrap();
        older.join().unwrap();
        let report = fs::read_to_string(folder.join("README.txt")).unwrap();
        assert!(
            report.contains("older: not sent") && report.contains("may be older"),
            "{report}"
        );
        assert!(report.contains("offline: not reached"), "{report}");
        assert!(
            report.contains("This-Computer: This-Computer-2/"),
            "{report}"
        );
        let here = folder.join("this-computer");
        let app = fs::read_to_string(here.join("app.log")).unwrap();
        assert!(app.contains("local window") && !app.contains("TestValue123"));
        assert_eq!(
            fs::read_to_string(here.join("crash.log")).unwrap(),
            "local crash\n"
        );
        assert!(!here.join("host.log").exists());
        assert!(!here.join("remote-log.jsonl").exists());
        assert_eq!(
            fs::read_to_string(folder.join("This-Computer-2/remote-log.jsonl")).unwrap(),
            "remote activity\n"
        );
        assert_eq!(
            fs::read_to_string(folder.join("This-Computer-2/host.log")).unwrap(),
            "remote host\n"
        );
        fs::remove_dir_all(logs).unwrap();
    }
}
