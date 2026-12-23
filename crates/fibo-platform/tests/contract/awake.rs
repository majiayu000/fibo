use fibo_platform::awake::{Awake, SUPPORTED};
use std::time::Duration;

#[test]
fn staying_awake_works_exactly_where_it_is_said_to() {
    let held = Awake::hold("fibo contract test", Duration::from_secs(5));
    assert_eq!(held.is_ok(), SUPPORTED, "{held:?}");
    if let Ok(held) = held {
        held.renew(Duration::from_secs(5)).unwrap();
    }
}
