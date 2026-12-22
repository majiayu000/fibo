use super::*;
use crate::content::{Background, Content, Turn};

// A Stop two days ago, then transcript housekeeping 39 minutes ago. Both
// timestamps survive a restart, even after the index corrects the file time.
#[test]
fn review_age_stays_at_completion_across_later_log_updates() {
    let now = 3 * 86400;
    let stop = now - 2 * 86400 - 3 * 3600;
    let mut w = workspace();
    let mut s = observation("s");
    s.runtime = Agent::Claude;
    s.updated = now - 39 * 60;
    let mut card = Content {
        turn: Turn::Completed,
        turn_started: stop - 310,
        signal_at: stop,
        updated: stop,
        ..Default::default()
    };
    let mut age = |c: &Content| {
        w.content.insert(s.id.clone(), c.clone().into());
        now - w.session_updated(&s)
    };
    assert_eq!(age(&card), now - stop);
    card.updated = now - 3600;
    assert_eq!(age(&card), now - stop);
    card.signal_at = 0;
    assert_eq!(age(&card), 3600);
    card.updated = 0;
    assert_eq!(age(&card), 39 * 60);
}

#[test]
fn open_work_and_a_new_turn_keep_their_own_activity() {
    let mut w = workspace();
    let mut s = observation("s");
    s.updated = 50;
    assert_eq!(w.session_updated(&s), 50);
    let mut card = Content {
        turn: Turn::Completed,
        turn_started: 10,
        signal_at: 20,
        updated: 30,
        ..Default::default()
    };
    let mut updated = |c: &Content| {
        w.content.insert(s.id.clone(), c.clone().into());
        w.session_updated(&s)
    };
    assert_eq!(updated(&card), 20);
    card.background = Some(Background {
        agents: 1,
        ..Default::default()
    });
    assert_eq!(updated(&card), 50);
    card.background = Some(Background {
        monitors: 1,
        ..Default::default()
    });
    assert_eq!(updated(&card), 50);
    card.background = None;
    card.turn = Turn::Running;
    card.turn_started = 60;
    card.updated = 60;
    assert_eq!(updated(&card), 60);
    card.turn = Turn::Completed;
    card.signal_at = 80;
    card.updated = 80;
    assert_eq!(updated(&card), 80);
}

#[test]
fn an_error_or_interruption_keeps_its_time_after_late_tool_output() {
    let mut w = workspace();
    let mut s = observation("s");
    s.updated = 100;
    for turn in [Turn::Error, Turn::Interrupted] {
        w.content.insert(
            s.id.clone(),
            Content {
                turn,
                turn_started: 10,
                signal_at: 20,
                updated: 80,
                ..Default::default()
            }
            .into(),
        );
        assert_eq!(w.session_updated(&s), 20);
    }
}
