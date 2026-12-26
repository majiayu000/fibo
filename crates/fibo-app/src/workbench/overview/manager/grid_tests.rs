use super::*;
use fibo_core::model::{StepMark, StepRef, Task, TaskStep, Workspace};
use fibo_core::task_flow;

/// `(name, what it waits for, done)`.
fn workspace(steps: &[(&str, &[&str], bool)]) -> Workspace {
    let steps = (steps.iter())
        .map(|(name, after, done)| TaskStep {
            name: (*name).into(),
            by: None,
            after: (after.iter())
                .map(|step| StepRef {
                    task: "task".into(),
                    step: (*step).into(),
                })
                .collect(),
            mark: match done {
                true => StepMark::Done {
                    said: "好了".into(),
                    left: None,
                },
                false => StepMark::Open,
            },
            from: None,
            at: 1,
        })
        .collect();
    Workspace {
        tasks: vec![Task {
            id: "task".into(),
            space: "space".into(),
            title: "上线".into(),
            description: String::new(),
            acceptance: vec![],
            agent: fibo_core::model::Agent::Claude,
        }],
        task_steps: Some([("task".to_owned(), steps)].into()),
        ..Workspace::default()
    }
}
fn grid(steps: &[(&str, &[&str], bool)], room: usize, unfolded: bool) -> Grid {
    let w = workspace(steps);
    let flow = task_flow::flow(&w, &w.tasks[0], 1).unwrap();
    Grid::new(&flow, |_| false, room, unfolded)
}
/// Every box can be reached: each piece of wire begins where a box or another piece ends.
fn joined(lines: &[Line]) {
    let on = |p: (f32, f32), l: &Line| {
        let within = |v: f32, a: f32, b: f32| v >= a.min(b) - 0.01 && v <= a.max(b) + 0.01;
        within(p.0, l.from.0, l.to.0) && within(p.1, l.from.1, l.to.1)
    };
    for (i, l) in lines.iter().enumerate() {
        assert!(l.from.0 == l.to.0 || l.from.1 == l.to.1, "straight: {l:?}");
        let others = || lines.iter().enumerate().filter(|(j, _)| *j != i);
        assert!(
            lines.len() == 1 || others().any(|(_, o)| on(l.from, o) || on(l.to, o)),
            "loose: {l:?}"
        );
    }
}

#[test]
fn three_into_one_share_an_upright_and_the_rest_waits_dashed() {
    let grid = grid(
        &[
            ("取帧", &[], true),
            ("确认卡", &[], true),
            ("尺寸", &[], false),
            ("部署", &["取帧", "确认卡", "尺寸"], false),
        ],
        4,
        false,
    );
    assert_eq!(grid.per, 3, "short flows keep three places a row");
    let lines = grid.lines(784.);
    joined(&lines);
    let uprights: Vec<&Line> = lines.iter().filter(|l| l.from.0 == l.to.0).collect();
    assert_eq!(uprights.len(), 1);
    assert!(!uprights[0].walked, "one of them is not done");
    let out: Vec<bool> = (lines.iter())
        .filter(|l| l.from.1 == l.to.1)
        .map(|l| l.walked)
        .collect();
    assert_eq!(out, [true, true, false, false]);
}

#[test]
fn wires_that_do_not_join_stand_apart() {
    // 甲 goes on to both, 乙 only to the second: one upright would read as 乙 → 丙 too.
    let grid = grid(
        &[
            ("甲", &[], true),
            ("乙", &[], true),
            ("丙", &["甲"], false),
            ("丁", &["甲", "乙"], false),
            ("戊", &["乙"], false),
        ],
        4,
        false,
    );
    let lines = grid.lines(784.);
    joined(&lines);
    let mut uprights: Vec<f32> = (lines.iter())
        .filter(|l| l.from.0 == l.to.0)
        .map(|l| l.from.0)
        .collect();
    uprights.dedup();
    assert_eq!(uprights.len(), 2, "{lines:?}");
}

#[test]
fn a_wire_past_a_column_has_its_own_room() {
    let grid = grid(
        &[
            ("写", &[], true),
            ("查", &["写"], true),
            ("改", &["查"], false),
            ("配图", &["写"], false),
            ("发", &["改", "配图"], false),
        ],
        4,
        false,
    );
    joined(&grid.lines(784.));
    let rows: Vec<_> = grid.rows().collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0][1].last(),
        Some(&&Cell::Pass),
        "配图 stands with 改, so its wire passes 查: {:?}",
        rows[0]
    );
    assert_eq!(grid.row_height(0), NODE * 2. + GAP);
}

#[test]
fn a_long_flow_folds_what_is_done_first_then_goes_on_below() {
    let chain: [(&str, &[&str], bool); 7] = [
        ("一", &[], true),
        ("二", &["一"], true),
        ("三", &["二"], false),
        ("四", &["三"], false),
        ("五", &["四"], false),
        ("六", &["五"], false),
        ("七", &["六"], false),
    ];
    let folded = grid(&chain, 4, false);
    let rows: Vec<_> = folded.rows().collect();
    assert_eq!(rows[0][0], [&Cell::Folded(vec![0, 1])]);
    assert_eq!([rows[0].len(), rows[1].len()], [4, 2]);
    assert!(folded.folds);
    joined(&folded.lines(784.));

    let open = grid(&chain, 4, true);
    let rows: Vec<_> = open.rows().collect();
    assert_eq!([rows[0].len(), rows[1].len()], [4, 3]);
    assert!(open.folds, "it can be folded again");
    let lines = open.lines(784.);
    joined(&lines);
    // Every row's boxes stay between 0 and the width; only the turn goes a little past.
    let reach = |x: f32| (-AROUND..=784. + AROUND + 0.01).contains(&x);
    assert!(lines.iter().all(|l| reach(l.from.0) && reach(l.to.0)));
}

#[test]
fn a_narrow_window_has_fewer_columns_and_never_none() {
    assert_eq!(
        [room(0.), room(150.), room(784.), room(4000.)],
        [1, 1, 4, 4]
    );
    let one = grid(&[("一", &[], false), ("二", &["一"], false)], 1, false);
    assert_eq!(one.rows().count(), 2);
    joined(&one.lines(150.));
}
