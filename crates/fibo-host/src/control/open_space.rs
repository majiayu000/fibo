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

pub(super) fn open(
    a: &Args,
    w: &Workspace,
    space: &str,
    agent: Agent,
    worktree: Option<&str>,
) -> io::Result<Opened> {
    let mut cwd = match a.value("cwd") {
        Some(dir) => fibo_platform::fs::canonical(Path::new(dir))
            .map_err(|e| io::Error::other(t!("--cwd {dir}：{e}", dir, e)))?
            .to_string_lossy()
            .into_owned(),
        None => {
            let home = fibo_platform::dirs::home_str();
            match w.space_start(space, home.as_deref()) {
                dir if Path::new(&dir).is_dir() => dir,
                _ => home.unwrap_or_default(),
            }
        }
    };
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
            cwd,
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
    match attempt(&a.socket, &request) {
        Settled::Unknown { sent: true, error } => Err(io::Error::new(
            error.kind(),
            t!(
                "无法确认终端 {id} 是否已启动，请先用 fibo list 核对\n{error}",
                id,
                error
            ),
        )),
        settled => settled.into_result().map(|_| Opened {
            tab: Some(tab),
            tab_title: super::todo::space_name(w, space).to_owned(),
            id,
            beside: None,
            overflow: None,
            worktree,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Args {
        let run = COMMANDS.iter().find(|c| c.name == "run").unwrap();
        Args::parse(words.iter().map(|s| s.to_string()), run).unwrap()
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
