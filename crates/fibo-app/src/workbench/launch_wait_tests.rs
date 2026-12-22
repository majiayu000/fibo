use crate::host::store::{Launch, Store};
use fibo_core::protocol::Request;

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
    assert!(store.admit_launch(&additional));
    assert_eq!(store.next_launch(), None);

    store.begin_busy(None);
    assert!(!store.admit_launch(&Launch::default()));
    assert!(!store.admit_launch(&additional));
    store.hold(Request::Workspace, None);
    store.end_busy();
    // Requests asked for meanwhile go first; then the latest launch, once.
    assert!(matches!(
        store.next_queued(),
        Some((Request::Workspace, None))
    ));
    assert_eq!(store.next_launch(), Some(additional));
    assert_eq!(store.next_launch(), None);
}
