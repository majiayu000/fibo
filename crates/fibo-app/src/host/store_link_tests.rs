use super::store::{CUT_OFF_NOTICE, Store};
use crate::connection::StatusLink;
use fibo_core::protocol::{RecognitionPhase, RecognitionStatus};
use std::time::Instant;

#[test]
fn a_worker_warning_follows_the_live_status_even_without_a_new_revision() {
    use fibo_core::protocol::HostWorker;
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let mut store = Store::new("/nonexistent/mooring.sock".into(), tx);
    let mut live = RecognitionStatus {
        phase: RecognitionPhase::Healthy,
        failed_workers: [HostWorker::Archive, HostWorker::RegistryWatch].into(),
        ..RecognitionStatus::default()
    };
    store.set_recognition(live.clone(), 0);
    let active = store.host_degraded();
    assert_eq!(
        store.worker_warnings(),
        Some(vec![
            t!("无法监听 Agent 注册目录，正在重试。").to_owned(),
            t!("无法归档旧会话。").to_owned(),
        ])
    );
    store.take_link(StatusLink::Lost("fixture".into()), 0);
    let stale = store.host_degraded();
    assert_eq!(store.worker_warnings(), None);
    live.failed_workers.remove(&HostWorker::RegistryWatch);
    store.set_recognition(live, 0);
    let partial = store.host_degraded();
    assert_eq!(
        store.worker_warnings(),
        Some(vec![t!("无法归档旧会话。").to_owned()])
    );
    store.set_recognition(RecognitionStatus::default(), 0);
    assert_eq!(store.worker_warnings(), None);
    assert_eq!(
        [active, stale, partial, store.host_degraded()],
        [true, false, true, false]
    );
}

/// A host that died stayed gone behind 「后台连接断开，正在重新连接…」: the status link only
/// retried the old socket, and a new host came only from the small 「重新连接」 (11-25). Once
/// cut off the window starts one, once per outage; a failed start stops the strip promising.
#[test]
fn a_cut_off_link_starts_the_host_once_per_outage() {
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let mut store = Store::new("/nonexistent/mooring.sock".into(), tx);
    store.take_link(
        StatusLink::Lost("识别状态连接中断：connection refused".into()),
        0,
    );
    assert!(!store.start_host_once(), "a blip within the grace period");

    store.take_link(
        StatusLink::Status {
            instance: "fake".into(),
            status: Box::default(),
        },
        0,
    );
    let long_ago = Instant::now() - CUT_OFF_NOTICE;
    store.lost_at("识别状态连接中断：connection refused".into(), long_ago);
    assert!(store.start_host_once(), "cut off, and no host was started");
    assert!(
        !store.start_host_once(),
        "a second start in the same outage"
    );
    assert!(!store.start_failed());
    store.note_start_failed();
    assert!(
        store.start_failed(),
        "the strip still says it is reconnecting"
    );

    // The host answers again: the next outage gets its own start.
    store.take_link(
        StatusLink::Status {
            instance: "fake".into(),
            status: Box::default(),
        },
        0,
    );
    assert!(!store.start_failed());
    store.lost_at("识别状态连接中断：broken pipe".into(), long_ago);
    assert!(store.start_host_once(), "a later outage started no host");
}

/// Woken from sleep, the host found a deleted log folder and said recognition was
/// Interrupted; every connection still worked, yet the window showed 「后台连接断开」 for
/// good. Only a dropped link is a cut; a status of any phase means the host answered.
#[test]
fn a_host_saying_interrupted_is_not_a_cut_link() {
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let mut store = Store::new("/nonexistent/mooring.sock".into(), tx);
    let interrupted = RecognitionStatus {
        phase: RecognitionPhase::Interrupted,
        detail: "日志目录暂不可用，等待重建事件".into(),
        ..RecognitionStatus::default()
    };
    store.take_link(
        StatusLink::Status {
            instance: "fake".into(),
            status: Box::new(interrupted),
        },
        0,
    );
    assert!(!store.link_down(), "a host status is not a cut link");
    assert_eq!(store.recognition().phase, RecognitionPhase::Interrupted);

    store.take_link(StatusLink::Lost("识别状态连接中断：broken pipe".into()), 0);
    assert!(store.link_down());
    assert_eq!(
        store.cut_off_reason(),
        Some("识别状态连接中断：broken pipe")
    );
    // The last status stays on screen while the link is down.
    assert_eq!(store.recognition().phase, RecognitionPhase::Interrupted);

    store.take_link(
        StatusLink::Status {
            instance: "fake".into(),
            status: Box::default(),
        },
        0,
    );
    assert!(!store.link_down());
}

/// One background refresh cut off mid-reply (a newer host taking over) left 「RPC receive
/// reply: failed to fill whole buffer」 on the window for good, though every refresh after
/// it worked. A success clears what a refresh put there, and only that.
#[test]
fn a_refresh_that_works_again_clears_only_its_own_error() {
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let mut store = Store::new("/nonexistent/mooring.sock".into(), tx);
    let cut = "RPC receive reply: failed to fill whole buffer".to_owned();
    store.settle_sync(Some(cut.clone()));
    assert_eq!(store.shown_error(None), Some(cut.as_str()));
    store.settle_sync(None);
    assert_eq!(store.shown_error(None), None);

    // The action keeps its message (and retry) through a failed refresh.
    let action = Some("没发出去：后台没有响应");
    store.settle_sync(Some(cut.clone()));
    assert_eq!(store.shown_error(action), action);
    assert_eq!(store.shown_error(None), Some(cut.as_str()));
    store.settle_sync(None);
    assert_eq!(store.shown_error(action), action);
    assert_eq!(store.shown_error(Some(&cut)), Some(cut.as_str()));
}

/// The host sends several statuses per change (titles, hints, commands); each one that
/// came during a refresh queued another fetch of the same revision, twice per change
/// (11-19). The refresh in flight looks at the revision once it lands instead.
#[test]
fn statuses_during_a_refresh_do_not_queue_another() {
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let mut store = Store::new("/nonexistent/mooring.sock".into(), tx);
    let at = |revision| RecognitionStatus {
        workspace_revision: revision,
        ..RecognitionStatus::default()
    };
    store.set_recognition(at(8), 7);
    assert!(store.follow(8, 7));
    assert!(store.begin_sync());
    store.set_recognition(at(8), 7);
    assert!(
        !store.follow(8, 7),
        "a status during the refresh fetched again"
    );
    assert!(!store.end_sync());
    // It landed at 8: nothing more. Had the host moved on, it is behind.
    assert!(!store.behind(8));
    store.set_recognition(at(9), 8);
    assert!(store.behind(8) && store.follow(9, 8));
}

#[test]
fn a_new_instance_accepts_a_restored_revision_and_rejects_a_late_reply() {
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let mut store = Store::new("/nonexistent/fibo.sock".into(), tx);
    let status = |instance: &str, revision| StatusLink::Status {
        instance: instance.into(),
        status: Box::new(RecognitionStatus {
            workspace_revision: revision,
            ..RecognitionStatus::default()
        }),
    };

    store.take_link(status("before", 7), 7);
    assert!(store.accept_workspace(Some("before"), 7, 7));
    assert!(store.begin_sync());
    store.take_link(status("restored", 2), 7);
    assert!(!store.accept_workspace(Some("before"), 8, 7));
    assert!(
        store.end_sync(),
        "the old fetch queues a refresh for the new host"
    );
    assert!(
        store.follow(2, 7),
        "an equal or smaller revision still needs a refresh"
    );
    assert!(store.accept_workspace(Some("restored"), 2, 7));
    assert!(!store.accept_workspace(Some("before"), 9, 2));
    assert!(!store.behind(2));

    store.take_link(StatusLink::Lost("connection closed".into()), 2);
    store.take_link(status("restored", 2), 2);
    assert!(
        !store.follow(2, 2),
        "the same instance retains revision ordering"
    );
    assert!(!store.accept_workspace(Some("restored"), 1, 2));
    assert!(store.accept_workspace(Some("restored"), 3, 2));
}

#[test]
fn a_write_can_confirm_on_the_new_host_before_its_status_arrives() {
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let mut store = Store::new("/nonexistent/fibo.sock".into(), tx);
    assert!(store.observe_instance("before"));
    assert!(store.accept_workspace(Some("before"), 7, 7));

    assert!(store.observe_receipt(Some("before"), Some("after")));
    assert!(store.accept_workspace(Some("after"), 2, 7));
    assert!(
        !store.observe_instance("before"),
        "a queued status cannot restore the previous cache"
    );
    assert!(!store.observe_receipt(Some("before"), Some("before")));
    assert!(
        !store.observe_receipt(None, Some("unknown-old")),
        "an earlier caller cannot advance the current instance"
    );
    assert!(store.observe_instance("after"));
    assert_eq!(store.instance(), Some("after"));
}

#[test]
fn a_new_status_instance_waits_for_its_announced_workspace() {
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let mut store = Store::new("/nonexistent/fibo.sock".into(), tx);
    let status = |workspace_revision| RecognitionStatus {
        workspace_revision,
        ..RecognitionStatus::default()
    };

    assert!(store.observe_instance("first"));
    store.set_recognition(status(8), 6);
    assert!(store.follow(8, 6));
    assert!(store.accept_workspace(Some("first"), 7, 6));
    assert!(
        store.reconnecting_workspace(),
        "first confirmed delta still trails the announced revision"
    );
    assert!(store.accept_workspace(Some("first"), 8, 7));
    assert!(!store.reconnecting_workspace());
    assert!(
        !store.follow(8, 8),
        "accepting the announced revision does not fetch it again"
    );

    assert!(store.observe_instance("after-restart"));
    store.set_recognition(status(3), 8);
    assert!(
        store.reconnecting_workspace(),
        "an old instance's larger version does not confirm the new one"
    );
    assert!(!store.accept_workspace(Some("first"), 8, 8));
    assert!(store.accept_workspace(Some("after-restart"), 2, 8));
    assert!(store.reconnecting_workspace());
    assert!(store.accept_workspace(Some("after-restart"), 3, 2));
    assert!(!store.reconnecting_workspace());
}

#[test]
fn distinct_todos_with_the_same_title_queue_once_per_submission() {
    use fibo_core::{
        model::Edit,
        protocol::{Request, RequestId},
    };
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let mut store = Store::new("/nonexistent/audit.sock".into(), tx);
    let create = |name: &str| {
        let mut t = fibo_core::sample::every_state().tasks[0].clone();
        t.id = name.to_string();
        t.title = "same title".into();
        Request::Edit {
            request: Some(RequestId::fresh()),
            edit: Edit::AddTask(t),
        }
    };
    let a = create("A");
    let b = create("B");
    store.begin_busy(Some(&a));
    store.hold(a.clone(), None);
    store.hold(b.clone(), None);
    store.hold(b.clone(), None);
    store.end_busy();
    let Request::Edit { request: id, .. } = b else {
        unreachable!()
    };
    assert!(
        matches!(store.next_queued(), Some((Request::Edit { request, edit: Edit::AddTask(t) }, None)) if t.id == "B" && request == id)
    );
    assert!(store.next_queued().is_none());
}

#[test]
fn a_launch_after_a_save_does_not_rotate_the_remaining_queue() {
    use fibo_core::{
        model::Edit,
        protocol::{Request, RequestId},
    };
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let mut store = Store::new("/nonexistent/queued.sock".into(), tx);
    store.begin_busy(None);
    for id in ["b", "c"] {
        store.hold(
            Request::Edit {
                request: Some(RequestId::fresh()),
                edit: Edit::ClosePane {
                    terminal: id.into(),
                },
            },
            None,
        );
    }
    store.end_busy();
    store.begin_busy(None); // The first save immediately starts its Agent.
    assert!(store.next_queued().is_none());
    store.end_busy();
    for id in ["b", "c"] {
        assert!(
            matches!(store.next_queued(), Some((Request::Edit { edit: Edit::ClosePane{terminal}, .. }, None)) if terminal == id)
        );
    }
}
