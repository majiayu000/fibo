use crate::host::store::{Launch, Store};
use fibo_core::{model::Agent, protocol::Request};

#[test]
fn a_launch_during_another_action_starts_once_it_ends() {
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let mut store = Store::new("/nonexistent/mooring.sock".into(), tx);
    let additional = Launch {
        split: true,
        task: Some("task".to_owned()),
        another: true,
        ..Launch::default()
    };
    let mut agent = None;
    assert!(store.admit_launch(&additional, &mut agent));
    assert_eq!(store.next_launch(), None);

    store.begin_busy(None);
    assert!(!store.admit_launch(&Launch::default(), &mut agent));
    assert!(!store.admit_launch(&additional, &mut agent));
    store.hold(Request::Workspace);
    store.end_busy();
    // Requests asked for meanwhile go first; then the latest launch, once.
    assert!(matches!(store.next_queued(), Some(Request::Workspace)));
    assert_eq!(store.next_launch(), Some((additional, None)));
    assert_eq!(store.next_launch(), None);
}

#[test]
fn replacing_a_waiting_launch_replaces_its_agent_too() {
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let mut store = Store::new("/nonexistent/mooring.sock".into(), tx);
    let launch = Launch::default();
    for newest in [None, Some(Agent::Codex), Some(Agent::Claude)] {
        let mut pick = Some(Agent::Claude);
        store.begin_busy(None);
        assert!(!store.admit_launch(&launch, &mut pick));
        assert!(pick.is_none());
        assert!(store.has_queued_agent());
        // An empty shell does not stage a new Agent.
        if newest.is_some() {
            pick = newest;
        }
        assert!(!store.admit_launch(&launch, &mut pick));
        assert!(pick.is_none());
        store.end_busy();
        assert_eq!(store.has_queued_agent(), newest.is_some());
        assert_eq!(store.next_launch(), Some((launch.clone(), newest)));
        assert!(!store.has_queued_agent());
        assert_eq!(store.next_launch(), None);
    }
    let mut immediate = Some(Agent::Codex);
    assert!(store.admit_launch(&launch, &mut immediate));
    assert_eq!(immediate, Some(Agent::Codex));
}

#[test]
fn a_queued_notification_edit_does_not_restore_the_replaced_cli() {
    use fibo_core::model::{Edit, Settings};

    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let mut store = Store::new("/nonexistent/mooring.sock".into(), tx);
    // Welcome pins the folder, then queues the notification preference.
    store.begin_busy(None);
    store.hold(Request::Edit {
        request: None,
        edit: Edit::Settings(Settings {
            notifications: true,
            ..Settings::default()
        }),
    });
    let launch = Launch::default();
    let mut pick = Some(Agent::Codex);
    assert!(!store.admit_launch(&launch, &mut pick));
    assert!(pick.is_none());
    store.end_busy();

    let notification = store.next_queued().unwrap();
    assert!(matches!(
        &notification,
        Request::Edit {
            edit: Edit::Settings(settings),
            ..
        } if settings.notifications
    ));
    store.begin_busy(Some(&notification));
    // The last action while saving is a plain terminal, not a CLI.
    assert!(!store.admit_launch(&launch, &mut pick));
    store.end_busy();
    assert!(store.next_queued().is_none());
    assert_eq!(store.next_launch(), Some((launch, None)));
    assert_eq!(store.next_launch(), None);
}
