//! `fibo run --space`: an Agent in a new tab of a space, not beside whoever started it. 总管
//! hands work out this way: its own space holds nothing but itself.
use super::open::{split_argv, Opened};
use super::*;
use fibo_core::agent::Agent;
use fibo_core::delivery::{attempt, Settled};

/// What `--space` asks for, and what 总管 must say: None opens beside the caller as before.
pub(super) fn asked(w: &Workspace, a: &Args, from: &str) -> io::Result<Option<String>> {
    if let Some(needle) = a.value("space") {
        if a.has("split") {
            return Err(io::Error::other(t!("--space 和 --split 只能选一个")));
        }
        return super::todo::space_named(w, needle).map(Some);
    }
    if w.is_manager_terminal(from) {
        return Err(io::Error::other(t!(
            "总管派活要说开在哪个空间：--space <空间>；有：{spaces}",
            spaces = super::todo::space_names(w)
        )));
    }
    Ok(None)
}

fn start_dir(w: &Workspace, space: &str, cwd: Option<&str>) -> io::Result<String> {
    let dir = match cwd {
        Some(dir) => fibo_platform::fs::canonical(Path::new(dir))
            .map_err(|e| io::Error::other(t!("--cwd {dir}：{e}", dir, e)))?
            .to_string_lossy()
            .into_owned(),
        // Interactive terminals can suggest another project's recent folder. A delegated
        // task would start working there before anyone could correct that choice.
        None => w.space_start_dir(space).to_owned(),
    };
    let path = Path::new(&dir);
    if !path.is_absolute() || !path.is_dir() {
        return Err(io::Error::other(t!(
            "无法在空间「{space}」启动，请用 --cwd 指定有效的项目目录",
            space = super::todo::space_name(w, space)
        )));
    }
    Ok(dir)
}

pub(super) fn open(
    a: &Args,
    w: &Workspace,
    space: &str,
    agent: Agent,
    worktree: Option<&str>,
) -> io::Result<Opened> {
    let mut cwd = start_dir(w, space, a.value("cwd"))?;
    let worktree = match worktree {
        Some(name) => {
            let request = Request::NewWorktree {
                base: None,
                from: cwd,
                name: name.to_owned(),
            };
            cwd = match rpc(&a.socket, &request)? {
                Reply::Text(path) => path,
                other => return Err(io::Error::other(format!("unexpected reply: {other:?}"))),
            };
            Some(cwd.clone())
        }
        None => None,
    };
    let command = [agent.command()];
    let id = uuid::Uuid::new_v4().simple().to_string();
    let colors = fibo_core::scheme::LaunchColors::for_socket(&a.socket, space);
    let tab = format!("tab-{id}");
    let request = Request::LaunchTab {
        launch: Box::new(Request::Launch {
            id: id.clone(),
            space: space.to_owned(),
            argv: split_argv(&fibo_platform::shell::interactive(), &command),
            cwd: cwd.clone(),
            cols: 100,
            rows: 30,
            scheme: colors.base(),
            colors: Some(colors),
            start: fibo_host::codex_split_start(&command),
        }),
        task_to_start: None,
        tab: Tab {
            id: tab.clone(),
            space: space.to_owned(),
            default_task: None,
            title: String::new(),
            layout: Some(Layout::Leaf(id.clone())),
        },
    };
    let reply = match attempt(&a.socket, &request) {
        Settled::Unknown { sent: true, error } => {
            return Err(io::Error::new(
                error.kind(),
                t!(
                    "无法确认终端 {id} 是否已启动，请先用 fibo list 核对\n{error}",
                    id,
                    error
                ),
            ))
        }
        settled => settled.into_result()?,
    };
    // A directory can disappear while the launch waits. The host may then start the
    // terminal in the space root or home. Its launch receipt says which folder it used.
    if !matches!(reply, Reply::Workspace(after)
        if after.terminals.iter().any(|t| t.id == id && t.cwd == cwd))
    {
        return Err(io::Error::other(t!(
            "无法确认终端 {id} 在「{cwd}」启动，未交任务，请用 fibo read {id} 核对",
            id,
            cwd
        )));
    }
    Ok(Opened {
        tab: Some(tab),
        tab_title: super::todo::space_name(w, space).to_owned(),
        id,
        beside: None,
        overflow: None,
        worktree,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Args {
        let run = COMMANDS.iter().find(|c| c.name == "run").unwrap();
        Args::parse(words.iter().map(|s| s.to_string()), run).unwrap()
    }

    #[test]
    fn a_run_never_borrows_another_spaces_folder_or_falls_back_home() {
        let project = env!("CARGO_MANIFEST_DIR");
        let mut w = Workspace::default();
        w.spaces.push(Space {
            id: "other".into(),
            name: "project".into(),
            cwd: project.into(),
        });
        w.spaces.push(Space {
            id: "target".into(),
            name: "project".into(),
            cwd: String::new(),
        });
        let ambiguous = args(&["codex", "work", "--space", "project"]);
        assert!(asked(&w, &ambiguous, "caller").is_err());
        let mut named = args(&["codex", "work", "--space", "target"]);
        let id = asked(&w, &named, "caller").unwrap().unwrap();
        // An interactive terminal would use the other project's directory here.
        assert_eq!(w.space_start(&id, None), project);
        let file = Path::new(project).join("Cargo.toml");
        let missing = file.join("missing");
        // A bad directory must be rejected before LaunchTab or NewWorktree sees it.
        named.socket = file.clone();
        for dir in ["", ".", missing.to_str().unwrap(), file.to_str().unwrap()] {
            w.spaces[1].cwd = dir.into();
            for worktree in [None, Some("topic")] {
                let error = open(&named, &w, &id, Agent::Codex, worktree)
                    .err()
                    .unwrap()
                    .to_string();
                assert!(error.contains("--cwd"), "{error}");
            }
        }
        for dir in ["", missing.to_str().unwrap(), file.to_str().unwrap()] {
            let error = start_dir(&w, &id, Some(dir)).unwrap_err().to_string();
            assert!(error.contains("--cwd"), "{error}");
        }
    }

    #[test]
    fn a_run_uses_the_selected_spaces_folder_or_its_own_last_directory() {
        let project = env!("CARGO_MANIFEST_DIR");
        let last = Path::new(project).join("src");
        let mut w = Workspace::default();
        w.spaces.push(Space {
            id: "target".into(),
            name: "project".into(),
            cwd: project.into(),
        });
        w.space_last_cwd
            .insert("target".into(), last.to_str().unwrap().into());
        assert_eq!(start_dir(&w, "target", None).unwrap(), project);
        w.spaces[0].cwd.clear();
        assert_eq!(
            start_dir(&w, "target", None).unwrap(),
            last.to_str().unwrap()
        );
        w.spaces[0].cwd = Path::new(project)
            .join("Cargo.toml")
            .to_str()
            .unwrap()
            .into();
        assert!(start_dir(&w, "target", None).is_err());
        let explicit = fibo_platform::fs::canonical(Path::new(project)).unwrap();
        assert_eq!(
            start_dir(&w, "target", Some(project)).unwrap(),
            explicit.to_str().unwrap()
        );
    }

    #[test]
    fn the_launch_receipt_must_put_the_new_terminal_in_the_requested_directory() {
        use super::super::prompt::tests::with_host;
        let project = fibo_platform::fs::canonical(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let project = project.to_str().unwrap();
        let tree = Path::new(project).join("src");
        let tree = tree.to_str().unwrap().to_owned();
        for worktree in [None, Some("topic")] {
            let expected = if worktree.is_some() { &tree } else { project };
            for actual in [Some(expected), Some("/"), None] {
                let mut id = String::new();
                let result = with_host(
                    |request| match request {
                        Request::NewWorktree { from, name, .. } => {
                            assert_eq!(from, project);
                            assert_eq!(Some(name.as_str()), worktree);
                            Reply::Text(tree.clone())
                        }
                        Request::LaunchTab { launch, .. } => {
                            let Request::Launch { id: new, cwd, .. } = *launch else {
                                panic!("a launch")
                            };
                            id = new;
                            assert_eq!(cwd, expected);
                            let mut w = fibo_core::sample::every_state();
                            // Another terminal in the right folder is not the launch receipt.
                            w.terminals[0].cwd = cwd;
                            if let Some(actual) = actual {
                                w.terminals[1].id = id.clone();
                                w.terminals[1].cwd = actual.into();
                            }
                            Reply::Workspace(w)
                        }
                        request => panic!("unexpected request: {request:?}"),
                    },
                    |dir| {
                        const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;
                        let alias = dir.join("alias");
                        let alias = match fibo_platform::fs::link_dir(project, &alias) {
                            Ok(()) => alias,
                            // Windows accounts can lack the right to create directory links.
                            // Still exercise canonicalization and every launch receipt.
                            Err(e)
                                if cfg!(windows)
                                    && (e.kind() == io::ErrorKind::PermissionDenied
                                        || e.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD)) =>
                            {
                                eprintln!("directory link refused: {e}");
                                Path::new(project).join("src").join("..")
                            }
                            Err(e) => panic!("{e}"),
                        };
                        let mut a = args(&[
                            "codex",
                            "work",
                            "--space",
                            "space",
                            "--cwd",
                            alias.to_str().unwrap(),
                        ]);
                        a.socket = dir.join("workbench.sock");
                        open(
                            &a,
                            &fibo_core::sample::every_state(),
                            "space",
                            Agent::Codex,
                            worktree,
                        )
                    },
                );
                assert!(!id.is_empty());
                if actual == Some(expected) {
                    assert_eq!(result.unwrap().id, id);
                } else {
                    let error = result
                        .err()
                        .expect("the task must not be handed over")
                        .to_string();
                    assert!(error.contains(&id) && error.contains(expected), "{error}");
                }
            }
        }
    }

    #[test]
    fn the_manager_has_to_say_where_and_others_need_not() {
        let mut w = fibo_core::sample::every_state();
        let first = w.spaces[0].clone();
        w.spaces.push(Space {
            id: MANAGER_SPACE.into(),
            name: "总管".into(),
            cwd: "/r/manager".into(),
        });
        w.tabs.push(Tab {
            id: "tab-m".into(),
            space: MANAGER_SPACE.into(),
            default_task: None,
            title: String::new(),
            layout: Some(Layout::Leaf("m".into())),
        });
        let other = w.tab_terminals(&w.tabs[0].id)[0].clone();
        let plain = args(&["codex", "修登录"]);
        assert_eq!(asked(&w, &plain, &other).unwrap(), None);
        let refused = asked(&w, &plain, "m").unwrap_err().to_string();
        assert!(refused.contains(&first.name), "{refused}");
        assert!(
            !refused.contains("总管、") && !refused.ends_with("总管"),
            "{refused}"
        );

        let named = args(&["codex", "修登录", "--space", &first.name]);
        assert_eq!(asked(&w, &named, "m").unwrap(), Some(first.id.clone()));
        // Work never lands in 总管's own space, whoever asks.
        let own = args(&["codex", "修登录", "--space", "总管"]);
        assert!(asked(&w, &own, &other).is_err());
        let both = args(&["codex", "修登录", "--space", &first.name, "--split"]);
        assert!(asked(&w, &both, &other).is_err());
    }
}
