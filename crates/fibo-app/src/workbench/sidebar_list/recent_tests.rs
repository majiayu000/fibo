use super::*;

#[test]
fn what_needs_you_leads_then_running_then_stopped_and_quiet_last() {
    let rows = [
        ("old-review", Bucket::Attention, Status::Review, 10),
        ("asking", Bucket::Attention, Status::Waiting, 5),
        ("running", Bucket::Running, Status::Running, 30),
        ("quiet", Bucket::Stale, Status::Stale, 1),
        ("failed", Bucket::Attention, Status::Error, 40),
        ("new-review", Bucket::Attention, Status::Review, 50),
    ];
    let order = recent_order(&rows);
    assert_eq!(order.need, ["asking", "failed", "new-review", "old-review"]);
    assert_eq!(order.running, ["running"]);
    assert!(order.stopped.is_empty());
    assert_eq!(order.quiet, ["quiet"]);
}

/// 要你处理 holds asking, failed and finished rows in one bucket (11-03); a finished
/// turn that moved last must still not sit above one waiting for your answer.
#[test]
fn inside_needs_you_what_blocks_comes_before_a_newer_finished_turn() {
    let rows = [
        ("review", Bucket::Attention, Status::Review, 80),
        ("asking", Bucket::Attention, Status::Waiting, 20),
        ("failed", Bucket::Attention, Status::Error, 30),
        ("asking-new", Bucket::Attention, Status::Waiting, 70),
    ];
    let order = recent_order(&rows);
    assert_eq!(order.need, ["asking-new", "asking", "failed", "review"]);
}

/// 「为什么这个排序1分钟的会拍到下面啊」(12-03): a 等后台 row that moved a minute ago sat
/// under a day-old 等你验收 at the bottom of 要你处理. A monitor or a wakeup brings it
/// back by itself, so it is in 在跑, by when its turn started like a running one.
#[test]
fn waiting_on_a_wakeup_sits_in_running_not_needs_you() {
    let rows: Vec<_> = [
        ("day-old-review", Status::Review, 10),
        ("background", Status::Background, 90),
        ("running", Status::Running, 50),
    ]
    .into_iter()
    .map(|(id, g, when)| (id, bucket(g), g, when))
    .collect();
    let order = recent_order(&rows);
    assert_eq!(order.need, ["day-old-review"]);
    assert_eq!(order.running, ["background", "running"]);
}

#[test]
fn history_splits_at_a_day_newest_first() {
    let now = 10 * 86_400;
    let rows = vec![
        ("two-days", now - 2 * 86_400),
        ("hour", now - 3_600),
        ("minute", now - 60),
        ("day-and-a-bit", now - 86_400),
    ];
    let (today, older) = split_today(rows, now);
    assert_eq!(today, ["minute", "hour"]);
    assert_eq!(older, ["day-and-a-bit", "two-days"]);
}

/// 「新建的内容为啥会出现在已完成」(12-01): a session just opened, not spoken to yet,
/// sat in the stopped rows that 已完成 shows. It has its own place, on top under no
/// heading, here and in another machine's list.
#[test]
fn a_session_just_opened_is_not_in_completed() {
    let rows = [
        ("done", Bucket::Stopped, Status::Closed, 10),
        ("new", Bucket::Fresh, Status::Fresh, 50),
        ("newer", Bucket::Fresh, Status::Fresh, 60),
    ];
    let order = recent_order(&rows);
    assert_eq!(order.fresh, ["newer", "new"]);
    assert_eq!(order.stopped, ["done"]);
    let groups = include_str!("../sidebar_recent.rs");
    assert!(groups.contains("for item in fresh"));
    for caller in [
        include_str!("session_list.rs"),
        include_str!("../sidebar_machine_views.rs"),
    ] {
        assert!(
            caller.contains("self.recent_rows("),
            "a list bypassed the shared groups"
        );
    }
}
