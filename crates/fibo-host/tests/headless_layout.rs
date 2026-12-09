//! With no window, the host sizes a tab's panes from its layout: a split shrinks the pane
//! it cuts, and a closed pane's room goes back to the rest (v0.1.6: a side tab kept
//! handing out 25×15 after half its panes closed, and OpenCode never started there).
#[path = "support/tied.rs"]
mod tied;
use fibo_core::{
    layout::{Axis, Layout},
    model::*,
    protocol::*,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use tied::SpawnTied;

struct Host {
    child: tied::Tied,
    socket: PathBuf,
}
impl Host {
    fn start(root: &Path) -> Self {
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "headless_layout_daemon",
                "--nocapture",
            ])
            .env("MOORING_FIXTURE_RUNTIME", root)
            .env("MOORING_REMOTE_EXE", env!("CARGO_BIN_EXE_fibo"))
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn_tied()
            .unwrap();
        let socket = root.join("workbench.sock");
        let until = Instant::now() + Duration::from_secs(30);
        while rpc(&socket, &Request::Workspace).is_err() {
            assert!(Instant::now() < until, "host never listened");
            std::thread::sleep(Duration::from_millis(20));
        }
        Self { child, socket }
    }
    fn edit(&self, edit: Edit) {
        rpc(
            &self.socket,
            &Request::Edit {
                request: None,
                edit,
            },
        )
        .unwrap();
    }
    fn launch(&self, id: &str, cols: u16, rows: u16) {
        let launch = Request::Launch {
            id: id.into(),
            space: "s".into(),
            argv: vec!["/bin/sh".into(), "-c".into(), "exec sleep 60".into()],
            cwd: std::env::temp_dir().display().to_string(),
            cols,
            rows,
            scheme: Default::default(),
            colors: None,
            start: None,
        };
        rpc(&self.socket, &launch).unwrap();
    }
    /// `new` beside `target`, started at the size the split promises it.
    fn split(&self, target: &str, new: &str, axis: Axis) {
        let (cols, rows) = match rpc(
            &self.socket,
            &Request::SplitRoom {
                target: target.into(),
                axis,
                share: 5000,
            },
        )
        .unwrap()
        {
            Reply::Size { cols, rows } => (cols, rows),
            other => panic!("{other:?}"),
        };
        self.launch(new, cols, rows);
        self.edit(Edit::SplitPane {
            target: target.into(),
            terminal: new.into(),
            axis,
            before: false,
            share: 5000,
            forced: false,
        });
    }
    /// The pane's width and half its height, as the host measures it for a split.
    fn size(&self, id: &str) -> (u16, u16) {
        match rpc(
            &self.socket,
            &Request::SplitRoom {
                target: id.into(),
                axis: Axis::Down,
                share: 5000,
            },
        )
        .unwrap()
        {
            Reply::Size { cols, rows } => (cols, rows),
            other => panic!("{other:?}"),
        }
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.child.kill_tree();
        let _ = fs::remove_file(&self.socket);
    }
}

#[test]
fn without_a_window_a_split_and_a_close_resize_the_panes_of_the_tab() {
    let root = std::env::temp_dir().join(format!("kl-hl-{}", uuid::Uuid::new_v4().simple()));
    let h = Host::start(&root);
    h.edit(Edit::AddSpace(Space {
        id: "s".into(),
        name: "s".into(),
        cwd: String::new(),
    }));
    h.launch("a", 100, 30);
    h.edit(Edit::CreateTab {
        tab: Tab {
            id: "side".into(),
            space: "s".into(),
            default_task: None,
            title: String::new(),
            layout: Some(Layout::Leaf("a".into())),
        },
    });
    // The side tab of the v0.1.6 run: right, right, then down.
    h.split("a", "b", Axis::Right);
    h.split("b", "c", Axis::Right);
    h.split("c", "d", Axis::Down);
    assert_eq!(
        h.size("a"),
        (50, 15),
        "the first pane gave half to the second"
    );
    assert_eq!(h.size("b"), (25, 15));
    assert_eq!(h.size("c"), (25, 7), "25×15");
    assert_eq!(h.size("d"), (25, 7), "25×15");
    h.edit(Edit::ClosePane {
        terminal: "a".into(),
    });
    h.edit(Edit::ClosePane {
        terminal: "c".into(),
    });
    assert_eq!(h.size("b"), (50, 15), "b and d share the whole tab again");
    assert_eq!(h.size("d"), (50, 15));
    drop(h);
    let _ = fs::remove_dir_all(&root);
}

#[test]
#[ignore = "subprocess daemon entry for this file's tests"]
fn headless_layout_daemon() {
    let root = PathBuf::from(std::env::var_os("MOORING_FIXTURE_RUNTIME").unwrap());
    fibo_host::serve_with_roots(&root, vec![(Agent::Codex, root.join("logs/codex"))]).unwrap();
}
