//! `fibo spaces`: the spaces there are and the folder each starts in, for whoever has to name
//! one (`fibo run --space`, `fibo todo add --space`).
use super::list_text::pad;
use super::*;
use fibo_core::reason::width;

pub(super) const USAGE: &str = tk!("\
fibo spaces [--json]                       有哪些空间，各自的目录和编号；说哪个空间时写名字或编号都行");

pub(super) fn spaces(a: Args) -> io::Result<()> {
    let w = workspace(&a.socket)?;
    if a.has("json") {
        let rows: Vec<_> = (w.shown_spaces())
            .map(|s| serde_json::json!({ "id": s.id, "name": s.name, "cwd": s.cwd }))
            .collect();
        println!("{:#}", serde_json::Value::from(rows));
        return Ok(());
    }
    print!("{}", text(&w));
    Ok(())
}

fn text(w: &Workspace) -> String {
    let widest = |of: fn(&Space) -> &str| w.shown_spaces().map(|s| width(of(s))).max().unwrap_or(0);
    let (name, cwd) = (widest(|s| &s.name), widest(|s| &s.cwd));
    (w.shown_spaces())
        .map(|s| format!("{}  {}  {}\n", pad(&s.name, name), pad(&s.cwd, cwd), s.id))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_space_but_the_managers_with_its_folder() {
        let mut w = fibo_core::sample::every_state();
        w.spaces.push(Space {
            id: MANAGER_SPACE.into(),
            name: "总管".into(),
            cwd: "/r/manager".into(),
        });
        let out = text(&w);
        assert_eq!(out.lines().count(), w.spaces.len() - 1);
        let first = &w.spaces[0];
        let line = out.lines().next().unwrap();
        assert!(line.starts_with(&first.name) && line.ends_with(&first.id));
        assert!(line.contains(&first.cwd));
    }
}
